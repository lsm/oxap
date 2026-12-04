package appserver

import (
	"context"
	"encoding/json"
	"errors"
	"maps"
	"slices"
	"time"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/codex/appserver/internal/native"
	"github.com/lsm/oxap/go/protocol"
)

const selectionTimeout = 5 * time.Second

var unexcludable = []string{
	"codex.command", "codex.file_change", "codex.subagent.activity",
	"codex.collab.spawnAgent", "codex.collab.sendInput", "codex.collab.resumeAgent",
	"codex.collab.wait", "codex.collab.closeAgent", "codex.collab.sendMessage",
	"codex.collab.followupTask", "codex.collab.interruptAgent", "codex.collab.listAgents",
}

func toolSelectionFeature() protocol.FeatureSupport {
	names, _ := json.Marshal(unexcludable)
	return protocol.FeatureSupport{Level: protocol.SupportDegraded, Scope: protocol.ScopeRun,
		Reason:      "Reattaches the thread with MCP tool filters. Built-ins stay enabled. A first run's choice must ride the open message.",
		Constraints: map[string]json.RawMessage{protocol.ConstraintUnexcludable: names}}
}

type toolSelection struct {
	catalog       []mcpServerStatus
	disabled      map[string][]string
	loaded        bool
	completedTurn bool
}

func readToolChoice(request protocol.MessageSubmitRequest) (*protocol.ToolChoice, error) {
	if len(request.ToolChoice) == 0 {
		return nil, nil
	}
	if !request.AllowsDegraded(protocol.FeatureToolSelection) {
		return nil, &adapter.DegradedControlError{Feature: protocol.FeatureToolSelection}
	}
	choice, err := request.ToolChoicePolicy()
	if err != nil {
		return nil, toolChoiceRefusal("tool_choice", "", err.Error())
	}
	if defect := choice.UnsatisfiableWithConstraints(nil, false, unexcludable); defect != nil {
		return nil, toolChoiceRefusal("tool_choice", defect.Tool, defect.Reason)
	}
	return choice, nil
}

func toolChoiceRefusal(field, tool, detail string) error {
	return &adapter.UnsupportedControlError{Feature: protocol.FeatureToolSelection, Reason: adapter.ControlUnsatisfiable, Field: field, Tool: tool, Detail: detail}
}

func disabledTools(choice *protocol.ToolChoice, catalog []mcpServerStatus) (map[string][]string, error) {
	var names []string
	seen := map[string]bool{}
	for _, server := range catalog {
		if server.Name == "" || server.Tools == nil {
			return nil, errors.New("Codex listed an invalid MCP server")
		}
		for _, tool := range server.Tools {
			name := mcpToolName(server.Name, tool.Name)
			if tool.Name == "" || seen[name] {
				return nil, errors.New("Codex listed an invalid or duplicate MCP tool")
			}
			names = append(names, name)
			seen[name] = true
		}
	}
	if defect := choice.UnsatisfiableWithConstraints(names, true, unexcludable); defect != nil {
		return nil, toolChoiceRefusal("tool_choice", defect.Tool, defect.Reason)
	}
	for _, name := range choice.Filter(names) {
		delete(seen, name)
	}
	disabled := make(map[string][]string)
	for _, server := range catalog {
		for _, tool := range server.Tools {
			if seen[mcpToolName(server.Name, tool.Name)] {
				disabled[server.Name] = append(disabled[server.Name], tool.Name)
			}
		}
		slices.Sort(disabled[server.Name])
	}
	return disabled, nil
}

func (selection *toolSelection) prepareOpen(ctx context.Context, factory ClientFactory, client Client, start native.ThreadStartParams, request protocol.MessageSubmitRequest) error {
	choice, err := readToolChoice(request)
	if err != nil || choice == nil {
		return err
	}
	selection.catalog, err = preflightMCP(ctx, factory, start)
	if err != nil {
		return err
	}
	selection.disabled, err = desiredFilters(ctx, client, start.Cwd, choice, selection.catalog)
	return err
}

func preflightMCP(ctx context.Context, factory ClientFactory, start native.ThreadStartParams) ([]mcpServerStatus, error) {
	ctx, cancel := context.WithTimeout(ctx, selectionTimeout)
	defer cancel()
	client, err := factory.Start(ctx)
	if err != nil {
		return nil, errors.New("Codex MCP discovery could not start")
	}
	defer client.Close()
	start.Ephemeral = true
	var result native.ThreadStartResponse
	if err := client.Call(ctx, native.MethodThreadStart, start, &result); err != nil || result.Thread.ID == "" {
		return nil, errors.New("Codex MCP discovery could not start an ephemeral thread")
	}
	return listMCP(ctx, client, result.Thread.ID)
}

func desiredFilters(ctx context.Context, client Client, cwd string, choice *protocol.ToolChoice, catalog []mcpServerStatus) (map[string][]string, error) {
	disabled, err := disabledTools(choice, catalog)
	if err != nil || len(disabled) == 0 {
		return disabled, err
	}
	ctx, cancel := context.WithTimeout(ctx, selectionTimeout)
	defer cancel()
	var reply struct {
		Config *struct {
			Servers map[string]struct {
				Disabled []string `json:"disabled_tools"`
			} `json:"mcp_servers"`
		}
	}
	params := map[string]string{}
	if cwd != "" {
		params["cwd"] = cwd
	}
	if err := queryCall(client)(ctx, "config/read", params, &reply); err != nil || reply.Config == nil {
		return nil, errors.New("Codex could not read the base MCP filters")
	}
	for server, names := range disabled {
		names = append(names, reply.Config.Servers[server].Disabled...)
		slices.Sort(names)
		disabled[server] = slices.Compact(names)
	}
	return disabled, nil
}

func (selection *toolSelection) loadedConfig(base map[string]any) map[string]any {
	if len(selection.disabled) == 0 {
		return base
	}
	config := make(map[string]any, len(base)+1)
	maps.Copy(config, base)
	servers := make(map[string]any)
	if attached, ok := base["mcp_servers"].(map[string]MCPSource); ok {
		for name, source := range attached {
			servers[name] = source
		}
	}
	for name, disabled := range selection.disabled {
		source, _ := servers[name].(MCPSource)
		overlay := map[string]any{"disabled_tools": disabled}
		if source.URL != "" {
			overlay["url"] = source.URL
			if len(source.HTTPHeaders) > 0 {
				overlay["http_headers"] = source.HTTPHeaders
			}
		}
		servers[name] = overlay
	}
	config["mcp_servers"] = servers
	return config
}

func (session *session) applyToolChoice(ctx context.Context, request protocol.MessageSubmitRequest) error {
	choice, err := readToolChoice(request)
	if err != nil {
		return err
	}
	selection := &session.selection
	var disabled map[string][]string
	if choice != nil {
		if selection.catalog == nil || (selection.loaded && len(selection.disabled) == 0) {
			selection.catalog, err = listMCP(ctx, session.client, session.threadID)
			if err != nil {
				return err
			}
		}
		disabled, err = desiredFilters(ctx, session.client, session.threadStart.Cwd, choice, selection.catalog)
		if err != nil {
			return err
		}
	}
	if selection.loaded && maps.EqualFunc(selection.disabled, disabled, slices.Equal[[]string]) {
		return nil
	}
	if !selection.completedTurn {
		return errors.New("a first Codex run's tool choice must ride the open message")
	}
	selection.loaded = false
	selection.disabled = disabled
	return session.reattach(ctx)
}

func (session *session) observeThreadClosed(params json.RawMessage) {
	var event struct{ ThreadID string }
	if json.Unmarshal(params, &event) != nil || event.ThreadID != session.threadID {
		return
	}
	session.mu.Lock()
	defer session.mu.Unlock()
	if session.threadClosed != nil {
		close(session.threadClosed)
		session.threadClosed = nil
	}
}

func (session *session) reattach(ctx context.Context) error {
	thread := map[string]string{"threadId": session.threadID}
	ctxCall, cancel := context.WithTimeout(ctx, selectionTimeout)
	defer cancel()
	closed := make(chan struct{})
	session.mu.Lock()
	session.threadClosed = closed
	session.mu.Unlock()
	defer func() {
		session.mu.Lock()
		session.threadClosed = nil
		session.mu.Unlock()
	}()
	var unsubscribed struct{ Status string }
	if err := session.client.Call(ctxCall, "thread/unsubscribe", thread, &unsubscribed); err != nil {
		return errors.New("Codex could not unsubscribe before applying the run policy")
	}
	if unsubscribed.Status == "unsubscribed" {
		wait, cancel := context.WithTimeout(ctx, selectionTimeout)
		select {
		case <-closed:
		case <-wait.Done():
		}
		cancel()
	}
	ctxCheck, cancelCheck := context.WithTimeout(ctx, selectionTimeout)
	defer cancelCheck()
	var loaded struct{ Data []string }
	if err := queryCall(session.client)(ctxCheck, "thread/loaded/list", map[string]any{}, &loaded); err != nil || loaded.Data == nil || slices.Contains(loaded.Data, session.threadID) {
		return errors.New("Codex could not confirm the thread unloaded before applying the run policy")
	}
	resume := session.threadResume
	resume.Config = session.selection.loadedConfig(resume.Config)
	level := session.snapshot().ReasoningLevel
	if level != "" {
		config := make(map[string]any, len(resume.Config)+1)
		maps.Copy(config, resume.Config)
		config["model_reasoning_effort"] = codexEffort(level)
		resume.Config = config
	}
	var result native.ThreadResumeResponse
	if err := session.client.Call(ctxCheck, native.MethodThreadResume, resume, &result); err != nil ||
		result.Thread.ID != session.threadID || confirmsHostPermissions(resume, result) != nil {
		return errors.New("Codex could not reattach the thread with the run policy")
	}
	session.selection.loaded = true
	return nil
}
