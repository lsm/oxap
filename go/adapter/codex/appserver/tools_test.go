package appserver

import (
	"context"
	"encoding/json"
	"errors"
	"testing"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/codex/appserver/internal/native"
	"github.com/lsm/oxap/go/protocol"
)

type catalogClient struct {
	*fakeClient
	pages []string
}

func (client *catalogClient) Call(ctx context.Context, method string, params, result any) error {
	if method != "mcpServerStatus/list" {
		return client.fakeClient.Call(ctx, method, params, result)
	}
	if _, bounded := ctx.Deadline(); !bounded {
		return errors.New("MCP catalog request has no deadline")
	}
	ask := params.(map[string]string)
	if ask["threadId"] != client.threadID {
		return errors.New("unexpected native thread")
	}
	page := client.pages[0]
	client.pages = client.pages[1:]
	if page == "" {
		return errors.New("unavailable MCP catalog")
	}
	return json.Unmarshal([]byte(page), result)
}

func TestMCPCallAttributionFollowsTheLastSuccessfulToolCatalog(t *testing.T) {
	client := &catalogClient{fakeClient: newFakeClient(), pages: []string{
		`{"data":[{"name":"ambient","tools":{}}],"nextCursor":"later"}`,
		`{"data":[{"name":"ambient","tools":{"lookup":{"name":"lookup","inputSchema":{"type":"object"}}}}]}`,
		"",
		`{"data":[],"nextCursor":"page-two"}`,
		`{"data":[],"nextCursor":"page-three"}`,
		`{"data":[],"nextCursor":"page-four"}`,
		`{"data":[],"nextCursor":"page-five"}`,
		`{"data":[]}`,
	}}
	ctx := context.Background()
	instance, err := New(Config{Factory: ClientFactoryFunc(func(context.Context) (Client, error) { return client, nil })})
	if err != nil {
		t.Fatal(err)
	}
	opened, err := instance.OpenWithSources(ctx, adapter.OpenRequest{
		SessionID: "session-1", Participant: protocol.Participant{ID: "user"},
	}, []MCPSource{{ID: "attached", URL: "https://mcp.example/attached"}})
	if err != nil {
		t.Fatal(err)
	}
	defer opened.Close(ctx)
	_, stream := submitFake(t, opened)
	client.send(t, native.MethodTurnStarted, native.TurnStartedNotification{ThreadID: client.threadID, Turn: native.Turn{ID: client.turnID, Status: native.TurnInProgress}})
	_ = nextEvent(t, stream)
	start := func(id, server string) native.ItemNotification {
		t.Helper()
		item := native.ItemNotification{ThreadID: client.threadID, TurnID: client.turnID,
			Item: native.Item{Type: "mcpToolCall", ID: id, Server: server, Tool: "lookup"}}
		client.send(t, native.MethodItemStarted, item)
		return item
	}
	check := func(kind protocol.EnvelopeType, source string) {
		t.Helper()
		event := nextEvent(t, stream)
		var payload protocol.ActionCallPayload
		if err := event.DecodePayload(&payload); err != nil || event.Type != kind || payload.Source != source {
			t.Fatalf("%s: got %s with source %q, want %q, decode error %v", kind, event.Type, payload.Source, source, err)
		}
	}
	ambient := start("first", "ambient")
	check(protocol.TypeActionCallRequested, "")
	check(protocol.TypeActionCallStarted, "")
	attached := start("second", "attached")
	check(protocol.TypeActionCallRequested, "attached")
	check(protocol.TypeActionCallStarted, "attached")

	list := func() (adapter.ToolCatalog, error) {
		return opened.(adapter.ToolLister).Tools(ctx, protocol.ToolsListRequest{
			SessionID: "session-1", AllowDegradedFeatures: []string{protocol.FeatureToolsList},
		})
	}
	catalog, err := list()
	if err != nil || len(catalog.Tools.Tools) != 1 || len(catalog.Tools.Sources) != 2 || catalog.Tools.Sources[0].Endpoint != "https://mcp.example/attached" {
		t.Fatalf("published catalog %+v, error %v", catalog, err)
	}
	ambient.Item.Result = json.RawMessage(`{}`)
	client.send(t, native.MethodItemCompleted, ambient)
	check(protocol.TypeActionCallCompleted, "")
	attached.Item.Result = json.RawMessage(`{}`)
	client.send(t, native.MethodItemCompleted, attached)
	check(protocol.TypeActionCallCompleted, "attached")
	if _, err := list(); err == nil {
		t.Fatal("failed native listing returned a catalog")
	}
	if _, err := list(); err == nil {
		t.Fatal("an MCP catalog with more than four pages was published")
	}
	_ = start("third", "ambient")
	check(protocol.TypeActionCallRequested, "ambient")
	check(protocol.TypeActionCallStarted, "ambient")
	catalog, err = list()
	if err != nil || len(catalog.Tools.Tools) != 0 || len(catalog.Tools.Sources) != 1 {
		t.Fatalf("empty catalog %+v, error %v", catalog, err)
	}
	_ = start("fourth", "attached")
	check(protocol.TypeActionCallRequested, "")
	check(protocol.TypeActionCallStarted, "")
	client.send(t, native.MethodTurnCompleted, native.TurnCompletedNotification{ThreadID: client.threadID, Turn: native.Turn{ID: client.turnID, Status: native.TurnInterrupted}})
	_ = drainClosed(t, stream)
}
