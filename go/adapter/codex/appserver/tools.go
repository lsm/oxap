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

type mcpStatusPage struct {
	Data []struct {
		Name       string
		HTTPOrigin string
		Tools      map[string]struct {
			Name        string
			Description string
			InputSchema json.RawMessage
		}
	}
	NextCursor string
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
	params := map[string]string{"threadId": session.threadID}
	cursors := make(map[string]bool)
	ctx, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()
	call := session.client.Call
	if query, ok := session.client.(interface {
		CallQuery(context.Context, string, any, any) error
	}); ok {
		call = query.CallQuery
	}
	for pageIndex := range maxMCPStatusPages {
		var page mcpStatusPage
		if err := call(ctx, "mcpServerStatus/list", params, &page); err != nil {
			if ctx.Err() != nil {
				return adapter.ToolCatalog{}, ctx.Err()
			}
			return adapter.ToolCatalog{}, errors.New("Codex could not list the thread's MCP tools")
		}
		if page.Data == nil {
			return adapter.ToolCatalog{}, errors.New("Codex returned no MCP catalog data")
		}
		for _, server := range page.Data {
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
		if page.NextCursor == "" {
			break
		}
		if pageIndex == maxMCPStatusPages-1 {
			return adapter.ToolCatalog{}, errors.New("Codex MCP tool catalog exceeded the page limit")
		}
		if cursors[page.NextCursor] {
			return adapter.ToolCatalog{}, errors.New("Codex repeated an MCP catalog cursor")
		}
		cursors[page.NextCursor] = true
		params["cursor"] = page.NextCursor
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
