package appserver

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"slices"
	"strings"
	"time"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/protocol"
)

const maxMCPStatusPages = 4

type mcpServerStatus struct {
	Name       string
	HTTPOrigin string
	Tools      map[string]struct {
		Name        string
		Description string
		InputSchema json.RawMessage
	}
}

func queryCall(client Client) func(context.Context, string, any, any) error {
	if query, ok := client.(interface {
		CallQuery(context.Context, string, any, any) error
	}); ok {
		return query.CallQuery
	}
	return client.Call
}

func listMCP(ctx context.Context, client Client, thread string) ([]mcpServerStatus, error) {
	ctx, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()
	params := map[string]string{"threadId": thread}
	cursors := make(map[string]bool)
	var servers []mcpServerStatus
	for range maxMCPStatusPages {
		var page struct {
			Data       []mcpServerStatus
			NextCursor string
		}
		if err := queryCall(client)(ctx, "mcpServerStatus/list", params, &page); err != nil {
			if ctx.Err() != nil {
				return nil, ctx.Err()
			}
			return nil, errors.New("Codex could not list the thread's MCP tools")
		}
		if page.Data == nil {
			return nil, errors.New("Codex returned no MCP catalog data")
		}
		servers = append(servers, page.Data...)
		if page.NextCursor == "" {
			return servers, nil
		}
		if cursors[page.NextCursor] {
			return nil, errors.New("Codex repeated an MCP catalog cursor")
		}
		cursors[page.NextCursor] = true
		params["cursor"] = page.NextCursor
	}
	return nil, errors.New("Codex MCP tool catalog exceeded the page limit")
}

func (session *session) Tools(ctx context.Context, request protocol.ToolsListRequest) (adapter.ToolCatalog, error) {
	session.listMu.Lock()
	defer session.listMu.Unlock()
	state, err := session.State(ctx)
	if err != nil {
		return adapter.ToolCatalog{}, err
	}
	if request.SessionID != "" && request.SessionID != state.SessionID {
		return adapter.ToolCatalog{}, adapter.ErrRunNotFound
	}
	if !request.AllowsDegraded(protocol.FeatureToolsList) {
		return adapter.ToolCatalog{}, &adapter.DegradedControlError{Feature: protocol.FeatureToolsList}
	}
	response := protocol.ToolsListResponse{SessionID: request.SessionID, Tools: []protocol.ToolDefinition{}}
	if request.SessionID == "" {
		return adapter.ToolCatalog{Revision: session.revision, Tools: response}, nil
	}
	response.Sources = state.Sources
	sources := make(map[string]bool, len(state.Sources))
	for _, source := range state.Sources {
		sources[source.ID] = true
	}
	attribution := make(map[string]string)
	session.opMu.Lock()
	servers := session.selection.catalog
	if session.selection.loaded && len(session.selection.disabled) == 0 {
		servers, err = listMCP(ctx, session.client, session.threadID)
	}
	session.opMu.Unlock()
	if err != nil {
		return adapter.ToolCatalog{}, err
	}
	for _, server := range servers {
		if server.Name == "" || server.Tools == nil {
			return adapter.ToolCatalog{}, errors.New("Codex listed an invalid MCP server")
		}
		if !sources[server.Name] {
			kind := protocol.ToolSourceProcess
			if server.HTTPOrigin != "" {
				kind = protocol.ToolSourceRemote
			}
			response.Sources = append(response.Sources, protocol.ToolSourceDescriptor{ID: server.Name, Kind: kind, Protocol: "mcp"})
			sources[server.Name] = true
		}
		for _, tool := range server.Tools {
			name := mcpToolName(server.Name, tool.Name)
			if tool.Name == "" || !bytes.HasPrefix(bytes.TrimSpace(tool.InputSchema), []byte("{")) || attribution[name] != "" {
				return adapter.ToolCatalog{}, errors.New("Codex listed an invalid or duplicate MCP tool")
			}
			response.Tools = append(response.Tools, protocol.ToolDefinition{
				Name: name, Description: tool.Description, InputSchema: tool.InputSchema,
				ExecutionOwner: endpointID, Source: server.Name,
			})
			attribution[name] = server.Name
		}
	}
	slices.SortFunc(response.Tools, func(a, b protocol.ToolDefinition) int { return strings.Compare(a.Name, b.Name) })
	session.mu.Lock()
	defer session.mu.Unlock()
	if session.closed {
		return adapter.ToolCatalog{}, adapter.ErrSessionClosed
	}
	if err := ctx.Err(); err != nil {
		return adapter.ToolCatalog{}, err
	}
	session.servedTools = attribution
	return adapter.ToolCatalog{Revision: session.revision, Tools: response}, nil
}

func mcpToolName(server, tool string) string {
	return "mcp." + server + "." + tool
}

func (session *session) mcpSource(server string, name string) string {
	if session.servedTools != nil {
		return session.servedTools[name]
	}
	for _, source := range session.state.Sources {
		if source.ID == server {
			return source.ID
		}
	}
	return ""
}
