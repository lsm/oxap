package serve_test

import (
	"context"
	"encoding/json"
	"errors"
	"slices"
	"strings"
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

func keptPrompts(t *testing.T, ctx context.Context, hub *serve.Hub, runs binding.Runs, id protocol.SessionID, records ...binding.RunRecord) {
	t.Helper()
	session, _, err := hub.Open(ctx, "memory", openRequestFor(id))
	if err != nil {
		t.Fatal(err)
	}
	if err := session.Close(ctx); err != nil {
		t.Fatal(err)
	}
	prompt, err := json.Marshal(protocol.MessageSubmitRequest{SessionID: id, Delivery: protocol.DeliveryQueue,
		Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("kept")}}})
	if err != nil {
		t.Fatal(err)
	}
	for _, record := range records {
		record.SessionID, record.Request = string(id), string(prompt)
		if err := runs.AppendRun(ctx, record); err != nil {
			t.Fatal(err)
		}
	}
}

func TestAReopenWithdrawsAHeldPromptByItsCurrentOrRootIDAndSendsTheRest(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), testTimeout)
	defer cancel()
	runs := binding.MemoryRuns()
	hub := boundHub(t, serve.Options{Runs: runs})
	keptPrompts(t, ctx, hub, runs, "session-withdraw",
		binding.RunRecord{Action: binding.RunAdmitted, RunID: "run-first"},
		binding.RunRecord{Action: binding.RunAdmitted, RunID: "run-sent"},
		binding.RunRecord{Action: binding.RunAdmitted, RunID: "run-root"},
		binding.RunRecord{Action: binding.RunAdmitted, RunID: "run-chained", Replaces: "run-root"},
	)

	_, state, err := hub.Open(ctx, "memory", base.OpenRequest{SessionID: "session-withdraw", Reopen: true, WithdrawHeld: []protocol.RunID{"run-first", "run-root"}})
	if err != nil {
		t.Fatal(err)
	}
	if state.Recovery == nil || len(state.Recovery.RedeliveredRuns) != 3 {
		t.Fatalf("recovery = %+v, want three held prompts reported", state.Recovery)
	}
	got := state.Recovery.RedeliveredRuns
	if !got[0].Withdrawn || got[0].PreviousRunID != "run-first" || got[0].RootRunID != "run-first" || got[0].RunID != "" {
		t.Fatalf("first = %+v, want run-first withdrawn with no run id", got[0])
	}
	if got[1].Withdrawn || got[1].PreviousRunID != "run-sent" || got[1].RunID == "" {
		t.Fatalf("second = %+v, want run-sent re-delivered", got[1])
	}
	if !got[2].Withdrawn || got[2].PreviousRunID != "run-chained" || got[2].RootRunID != "run-root" || got[2].RunID != "" {
		t.Fatalf("third = %+v, want run-chained withdrawn through its root id", got[2])
	}
	if len(state.ActiveRuns) != 1 || state.ActiveRuns[0].RunID != got[1].RunID {
		t.Fatalf("active runs = %+v, want only the re-delivered prompt queued", state.ActiveRuns)
	}
	open, err := runs.OpenRuns(ctx, "session-withdraw")
	if err != nil {
		t.Fatal(err)
	}
	for _, run := range open {
		if run.RunID == "run-first" || run.RunID == "run-chained" {
			t.Fatalf("open runs = %+v, want the withdrawn prompts deleted", open)
		}
	}
}

type unsettlingRuns struct {
	binding.Runs
	failing bool
}

func (r *unsettlingRuns) AppendRun(ctx context.Context, record binding.RunRecord) error {
	if r.failing && record.Action == binding.RunSettled {
		return errors.New("the run file is read-only")
	}
	return r.Runs.AppendRun(ctx, record)
}

func TestAWithdrawalTheRunFileCannotRecordIsNotReportedWithdrawnAndIsNotSent(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), testTimeout)
	defer cancel()
	runs := binding.MemoryRuns()
	store := &unsettlingRuns{Runs: runs}
	hub := boundHub(t, serve.Options{Runs: store})
	keptPrompts(t, ctx, hub, runs, "session-unsettled", binding.RunRecord{Action: binding.RunAdmitted, RunID: "run-kept"})
	store.failing = true

	_, state, err := hub.Open(ctx, "memory", base.OpenRequest{SessionID: "session-unsettled", Reopen: true, WithdrawHeld: []protocol.RunID{"run-kept"}})
	if err != nil {
		t.Fatal(err)
	}
	if state.Recovery != nil && len(state.Recovery.RedeliveredRuns) != 0 {
		t.Fatalf("recovery = %+v, want no withdrawal reported that the run file did not record", state.Recovery)
	}
	if len(state.ActiveRuns) != 0 {
		t.Fatalf("active runs = %+v, want the prompt the host withdrew left unsent", state.ActiveRuns)
	}
	open, err := runs.OpenRuns(ctx, "session-unsettled")
	if err != nil {
		t.Fatal(err)
	}
	if len(open) != 1 || open[0].RunID != "run-kept" {
		t.Fatalf("open runs = %+v, want run-kept still held for the next reopen", open)
	}
}

func TestAReopenWithdrawingAnUnknownRunIsRefusedBeforeAnyPromptIsSent(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), testTimeout)
	defer cancel()
	runs := binding.MemoryRuns()
	hub := boundHub(t, serve.Options{Runs: runs})
	keptPrompts(t, ctx, hub, runs, "session-typo", binding.RunRecord{Action: binding.RunAdmitted, RunID: "run-kept"})

	_, _, err := hub.Open(ctx, "memory", base.OpenRequest{SessionID: "session-typo", Reopen: true, WithdrawHeld: []protocol.RunID{"run-kpet"}})
	if !errors.Is(err, base.ErrInvalidRequest) || !strings.Contains(err.Error(), "run-kpet") {
		t.Fatalf("reopen err = %v, want invalid_request naming run-kpet", err)
	}
	if _, err := hub.Session("session-typo"); err == nil {
		t.Fatal("the refused reopen left the session open")
	}
	open, err := runs.OpenRuns(ctx, "session-typo")
	if err != nil {
		t.Fatal(err)
	}
	if len(open) != 1 || open[0].RunID != "run-kept" {
		t.Fatalf("open runs = %+v, want run-kept still held", open)
	}
}
