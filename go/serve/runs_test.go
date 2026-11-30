package serve_test

import (
	"context"
	"encoding/json"
	"testing"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/binding"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/serve"
)

func TestTheHubRecordsARunningRunAndAQueuedPromptUntilEachSettles(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), testTimeout)
	defer cancel()
	runs := binding.MemoryRuns()
	hub := boundHub(t, serve.Options{Runs: runs})
	session, _, err := hub.Open(ctx, "memory", openRequestFor("session-runs"))
	if err != nil {
		t.Fatal(err)
	}
	watcher, err := hub.Subscribe(ctx, session.ID())
	if err != nil {
		t.Fatal(err)
	}
	defer watcher.Close()
	submit := func(delivery protocol.RequestedDeliveryMode, text string) protocol.RunID {
		admission, err := session.Submit(ctx, base.SubmitRequest{Request: protocol.MessageSubmitRequest{
			SessionID: session.ID(), Delivery: delivery,
			Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent(text)}},
		}})
		if err != nil {
			t.Fatal(err)
		}
		return admission.RunID
	}
	running := submit(protocol.DeliveryAuto, "first")
	nextUntil(t, watcher, typeStop(protocol.TypeActionPermissionRequested))
	queued := submit(protocol.DeliveryQueue, "second")

	open, err := runs.OpenRuns(ctx, "session-runs")
	if err != nil {
		t.Fatal(err)
	}
	if len(open) != 2 || open[0].RunID != string(running) || open[1].RunID != string(queued) {
		t.Fatalf("open runs = %+v, want %s then %s", open, running, queued)
	}
	if !open[0].Started || open[0].Request != "" {
		t.Fatalf("running run = %+v, want it started and carrying no prompt", open[0])
	}
	var kept protocol.MessageSubmitRequest
	if err := json.Unmarshal([]byte(open[1].Request), &kept); err != nil {
		t.Fatalf("queued prompt %q: %v", open[1].Request, err)
	}
	if text, _ := kept.Messages[0].Content.Text(); open[1].Started || text != "second" {
		t.Fatalf("queued run = %+v, want it unstarted and carrying its prompt", open[1])
	}

	for _, run := range []protocol.RunID{queued, running} {
		if _, err := session.Cancel(ctx, run); err != nil {
			t.Fatal(err)
		}
		nextUntil(t, watcher, func(e protocol.Envelope) bool { return e.RunID == run && e.Type == protocol.TypeRunCancelled })
	}
	open, err = runs.OpenRuns(ctx, "session-runs")
	if err != nil {
		t.Fatal(err)
	}
	if len(open) != 0 {
		t.Fatalf("open runs = %+v, want none once both settled", open)
	}
}
