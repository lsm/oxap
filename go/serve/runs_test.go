package serve_test

import (
	"context"
	"encoding/json"
	"slices"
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

func TestAReopenSettlesTheRunARestartCutOffAndReportsItInterrupted(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), testTimeout)
	defer cancel()
	runs := binding.MemoryRuns()
	hub := boundHub(t, serve.Options{Runs: runs})
	session, _, err := hub.Open(ctx, "memory", openRequestFor("session-cut"))
	if err != nil {
		t.Fatal(err)
	}
	if err := session.Close(ctx); err != nil {
		t.Fatal(err)
	}
	for _, record := range []binding.RunRecord{
		{Action: binding.RunAdmitted, SessionID: "session-cut", RunID: "run-cut"},
		{Action: binding.RunStarted, SessionID: "session-cut", RunID: "run-cut"},
		{Action: binding.RunAdmitted, SessionID: "session-cut", RunID: "run-kept", Request: "{}"},
	} {
		if err := runs.AppendRun(ctx, record); err != nil {
			t.Fatal(err)
		}
	}

	_, state, err := hub.Open(ctx, "memory", base.OpenRequest{SessionID: "session-cut", Reopen: true})
	if err != nil {
		t.Fatal(err)
	}
	want := []protocol.InterruptedRun{{RunID: "run-cut", Cause: "restart", SettledBy: "inferred"}}
	if state.Recovery == nil || !state.Recovery.Recovered || !slices.Equal(state.Recovery.InterruptedRuns, want) {
		t.Fatalf("recovery = %+v, want it recovered with %+v interrupted", state.Recovery, want)
	}
	for _, active := range state.ActiveRuns {
		if active.RunID == "run-cut" {
			t.Fatalf("active runs = %+v, want the interrupted run settled rather than listed", state.ActiveRuns)
		}
	}
	open, err := runs.OpenRuns(ctx, "session-cut")
	if err != nil {
		t.Fatal(err)
	}
	if len(open) != 1 || open[0].RunID != "run-kept" {
		t.Fatalf("open runs = %+v, want only the queued prompt left for re-delivery", open)
	}
}

func TestAReopenRedeliversAPromptARestartLeftQueuedUnderANewRunID(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), testTimeout)
	defer cancel()
	runs := binding.MemoryRuns()
	hub := boundHub(t, serve.Options{Runs: runs})
	session, _, err := hub.Open(ctx, "memory", openRequestFor("session-kept"))
	if err != nil {
		t.Fatal(err)
	}
	if err := session.Close(ctx); err != nil {
		t.Fatal(err)
	}
	prompt, err := json.Marshal(protocol.MessageSubmitRequest{SessionID: "session-kept", Delivery: protocol.DeliveryQueue,
		Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("kept")}}})
	if err != nil {
		t.Fatal(err)
	}
	for _, record := range []binding.RunRecord{
		{Action: binding.RunAdmitted, SessionID: "session-kept", RunID: "run-cut"},
		{Action: binding.RunStarted, SessionID: "session-kept", RunID: "run-cut"},
		{Action: binding.RunAdmitted, SessionID: "session-kept", RunID: "run-kept", Request: string(prompt)},
	} {
		if err := runs.AppendRun(ctx, record); err != nil {
			t.Fatal(err)
		}
	}

	_, state, err := hub.Open(ctx, "memory", base.OpenRequest{SessionID: "session-kept", Reopen: true})
	if err != nil {
		t.Fatal(err)
	}
	if state.Recovery == nil || len(state.Recovery.RedeliveredRuns) != 1 {
		t.Fatalf("recovery = %+v, want one re-delivered prompt", state.Recovery)
	}
	carried := state.Recovery.RedeliveredRuns[0]
	if carried.PreviousRunID != "run-kept" || carried.RootRunID != "run-kept" || carried.RunID == "" || carried.RunID == "run-kept" || carried.Withdrawn {
		t.Fatalf("re-delivered = %+v, want run-kept carried under a new run id", carried)
	}
	if state.Status != protocol.SessionQueued || len(state.ActiveRuns) != 1 || state.ActiveRuns[0].RunID != carried.RunID ||
		state.ActiveRuns[0].Status != protocol.RunQueued || state.ActiveRuns[0].QueuePosition == nil || *state.ActiveRuns[0].QueuePosition != 1 {
		t.Fatalf("state = %s %+v, want the carrying run listed queued first", state.Status, state.ActiveRuns)
	}
	open, err := runs.OpenRuns(ctx, "session-kept")
	if err != nil {
		t.Fatal(err)
	}
	for _, run := range open {
		if run.RunID == "run-kept" || run.RunID == "run-cut" {
			t.Fatalf("open runs = %+v, want the replaced and the interrupted run closed", open)
		}
	}
}

func TestAReopenThatSubscribesSeesItsRedeliveredRunFromRunStarted(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), testTimeout)
	defer cancel()
	runs := binding.MemoryRuns()
	hub := boundHub(t, serve.Options{Runs: runs})
	session, _, err := hub.Open(ctx, "memory", openRequestFor("session-watched"))
	if err != nil {
		t.Fatal(err)
	}
	if err := session.Close(ctx); err != nil {
		t.Fatal(err)
	}
	prompt, err := json.Marshal(protocol.MessageSubmitRequest{SessionID: "session-watched", Delivery: protocol.DeliveryQueue,
		Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("kept")}}})
	if err != nil {
		t.Fatal(err)
	}
	if err := runs.AppendRun(ctx, binding.RunRecord{Action: binding.RunAdmitted, SessionID: "session-watched", RunID: "run-kept", Request: string(prompt)}); err != nil {
		t.Fatal(err)
	}

	opened, err := serve.OpenCompound(ctx, hub, "memory", base.OpenRequest{SessionID: "session-watched", Reopen: true}, serve.CompoundOpen{Subscribe: true, Stream: ctx})
	if err != nil {
		t.Fatal(err)
	}
	defer opened.Subscription.Close()
	if opened.State.Recovery == nil || len(opened.State.Recovery.RedeliveredRuns) != 1 {
		t.Fatalf("recovery = %+v, want one re-delivered prompt", opened.State.Recovery)
	}
	carrier := opened.State.Recovery.RedeliveredRuns[0].RunID
	first, err := opened.Subscription.Next()
	if err != nil {
		t.Fatal(err)
	}
	if first.Type != protocol.TypeRunStarted || first.RunID != carrier || first.Sequence == nil || *first.Sequence != 1 {
		t.Fatalf("first envelope = %s %s seq %v, want %s's run.started at sequence 1", first.Type, first.RunID, first.Sequence, carrier)
	}
}
