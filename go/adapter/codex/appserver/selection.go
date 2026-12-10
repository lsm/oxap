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
	skills        []string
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

func (selection *toolSelection) prepareOpen(ctx context.Context, factory ClientFactory, start native.ThreadStartParams, request protocol.MessageSubmitRequest) error {
	var err error
	selection.skills, err = readSkillChoice(request)
	if err != nil {
		return err
	}
	choice, err := readToolChoice(request)
	if err != nil || choice == nil {
		return err
	}
	selection.catalog, err = preflightMCP(ctx, factory, start)
	if err != nil {
		return err
	}
	selection.disabled, err = disabledTools(choice, selection.catalog)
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

func policyConfig(ctx context.Context, client Client, cwd string, base map[string]any, disabled map[string][]string) (map[string]any, error) {
	if len(disabled) == 0 {
		return base, nil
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
	config := make(map[string]any, len(base)+1)
	maps.Copy(config, base)
	servers := make(map[string]any)
	if attached, ok := base["mcp_servers"].(map[string]MCPSource); ok {
		for name, source := range attached {
			servers[name] = source
		}
	}
	for name, names := range disabled {
		names = slices.Concat(names, reply.Config.Servers[name].Disabled)
		slices.Sort(names)
		source, _ := servers[name].(MCPSource)
		overlay := map[string]any{"disabled_tools": slices.Compact(names)}
		if source.URL != "" {
			overlay["url"] = source.URL
			if len(source.HTTPHeaders) > 0 {
				overlay["http_headers"] = source.HTTPHeaders
			}
		}
		servers[name] = overlay
	}
	config["mcp_servers"] = servers
	return config, nil
}

func (session *session) applyRunPolicy(ctx context.Context, request protocol.MessageSubmitRequest) error {
	skills, err := readSkillChoice(request)
	if err != nil {
		return err
	}
	choice, err := readToolChoice(request)
	if err != nil {
		return err
	}
	selection := &session.selection
	var disabled map[string][]string
	if choice != nil && (choice.Allowed != nil || len(choice.Disallowed) > 0) {
		if selection.catalog == nil || (selection.completedTurn && selection.loaded && len(selection.disabled) == 0) {
			selection.catalog, err = listMCP(ctx, session.client, session.threadID)
			if err != nil {
				return err
			}
		}
		disabled, err = disabledTools(choice, selection.catalog)
		if err != nil {
			return err
		}
	}
	if selection.loaded && slices.Equal(selection.skills, skills) && maps.EqualFunc(selection.disabled, disabled, slices.Equal[[]string]) {
		return nil
	}
	if !selection.completedTurn {
		return errors.New("a first Codex run's choice must ride the open message")
	}
	resume := session.threadResume
	resume.Config, err = policyConfig(ctx, session.client, resume.Cwd, resume.Config, disabled)
	if err != nil {
		return err
	}
	resume.Config, err = skillConfig(ctx, session.client, session.skillDirectory, resume.Config, skills)
	if err != nil {
		return err
	}
	selection.loaded = false
	selection.skills = skills
	selection.disabled = disabled
	return session.reattach(ctx, resume)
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

func (session *session) reattach(ctx context.Context, resume native.ThreadResumeParams) error {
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
	var loaded struct{ Data []string }
	err := queryCall(session.client)(ctxCheck, "thread/loaded/list", map[string]any{}, &loaded)
	cancelCheck()
	if err != nil || loaded.Data == nil || slices.Contains(loaded.Data, session.threadID) {
		return errors.New("Codex could not confirm the thread unloaded before applying the run policy")
	}
	level := session.snapshot().ReasoningLevel
	if level != "" {
		config := make(map[string]any, len(resume.Config)+1)
		maps.Copy(config, resume.Config)
		config["model_reasoning_effort"] = codexEffort(level)
		resume.Config = config
	}
	ctxResume, cancelResume := context.WithTimeout(ctx, selectionTimeout)
	defer cancelResume()
	var result native.ThreadResumeResponse
	if err := session.client.Call(ctxResume, native.MethodThreadResume, resume, &result); err != nil ||
		result.Thread.ID != session.threadID || confirmsHostPermissions(resume, result) != nil {
		return errors.New("Codex could not reattach the thread with the run policy")
	}
	session.selection.loaded = true
	return nil
}
