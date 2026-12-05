package adapter_test

import (
	"context"
	"encoding/json"
	"testing"
	"time"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/adaptertest"
	"github.com/lsm/oxap/go/protocol"
)

func TestSessionSelectionCannotBeUndoneByRunAllowlist(t *testing.T) {
	ctx := context.Background()
	request := providingOpen(providedTool())
	request.ToolChoice = json.RawMessage(`{"disallowed":["lookup"]}`)
	session, err := adapter.NewMemory(adapter.Config{}).Open(ctx, request)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = session.Close(ctx) }()
	run := providedCallSubmit
	run.ToolChoice = json.RawMessage(`{"allowed":["scripted_tool","lookup"]}`)
	admission, stream, err := session.Submit(ctx, adapter.SubmitRequest{Request: run})
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _, _ = session.Cancel(ctx, admission.RunID) }()
	for _, want := range []protocol.EnvelopeType{protocol.TypeRunStarted, protocol.TypeContentDelta, protocol.TypeUserInputRequested} {
		if event := adaptertest.Next(t, stream, time.Second); event.Type != want {
			t.Fatalf("wanted %s, got %s", want, event.Type)
		}
	}
}
