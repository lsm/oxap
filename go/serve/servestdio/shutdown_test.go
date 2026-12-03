package servestdio

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"slices"
	"strings"
	"testing"
	"time"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/binding"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/serve"
)

func submitLine(t *testing.T, id int, session string) string {
	t.Helper()
	envelope := requestEnvelope(t, fmt.Sprintf("submit-%d", id), protocol.TypeSessionMessageSubmitRequest, protocol.MessageSubmitRequest{
		SessionID: protocol.SessionID(session), Delivery: protocol.DeliveryAuto,
		Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("run")}},
	}, session, "")
	return fmt.Sprintf(`{"id":%d,"op":"submit","session_id":%q,"request":%s}`, id, session, envelope)
}

func shutdownAnswer(t *testing.T, response responseLine) protocol.EndpointShutdownResponse {
	t.Helper()
	requireOK(t, response)
	var answer protocol.EndpointShutdownResponse
	if err := json.Unmarshal(response.Result, &answer); err != nil {
		t.Fatalf("shutdown answer %s: %v", response.Result, err)
	}
	return answer
}

func (f *frontend) stopsServing() {
	f.t.Helper()
	select {
	case err := <-f.done:
		if err != nil {
			f.t.Fatalf("serving ended with %v", err)
		}
	case <-time.After(10 * time.Second):
		f.t.Fatal("serving did not end after the shutdown")
	}
}

func TestShutdownWithNothingRunningStopsAtOnce(t *testing.T) {
	f := startFrontend(t, newTestHub(t, 64, 64), Options{})
	f.send(`{"id":1,"op":"shutdown"}`)
	if answer := shutdownAnswer(t, f.expectResponse(1)); answer.Outcome != protocol.ShutdownStopping || len(answer.ActiveRuns) != 0 {
		t.Fatalf("idle shutdown answered %+v, want stopping with no runs", answer)
	}
	f.stopsServing()
}

func TestShutdownWithoutAModeAsksTheHostToChooseAndChangesNothing(t *testing.T) {
	hub := newTestHub(t, 64, 64)
	openSession(t, hub, "busy")
	f := startFrontend(t, hub, Options{})
	f.send(submitLine(t, 1, "busy"))
	requireOK(t, f.expectResponse(1))
	f.send(`{"id":2,"op":"shutdown"}`)
	answer := shutdownAnswer(t, f.expectResponse(2))
	if answer.Outcome != protocol.ShutdownChoose || len(answer.ActiveRuns) != 1 || answer.ActiveRuns[0].SessionID != "busy" {
		t.Fatalf("shutdown with a run answered %+v, want choose listing the run", answer)
	}
	f.send(submitLine(t, 3, "busy"))
	requireOK(t, f.expectResponse(3))
	if err := f.finish(); err != nil {
		t.Fatalf("finish: %v", err)
	}
}

func TestGracefulShutdownLosesQueuedRunsRefusesNewWorkAndForceStopsIt(t *testing.T) {
	hub := newTestHub(t, 64, 64)
	openSession(t, hub, "busy")
	f := startFrontend(t, hub, Options{})
	f.send(submitLine(t, 1, "busy"))
	requireOK(t, f.expectResponse(1))
	f.send(submitLine(t, 2, "busy"))
	requireOK(t, f.expectResponse(2))
	f.send(`{"id":3,"op":"shutdown","request":{"mode":"graceful"}}`)
	answer := shutdownAnswer(t, f.expectResponse(3))
	if answer.Outcome != protocol.ShutdownDraining || len(answer.ActiveRuns) != 1 || len(answer.Lost) != 1 {
		t.Fatalf("graceful shutdown answered %+v, want draining with one running and one lost", answer)
	}
	if answer.ActiveRuns[0].Status == protocol.RunQueued {
		t.Fatalf("graceful shutdown kept the queued run active: %+v", answer)
	}
	f.send(submitLine(t, 4, "busy"))
	requireCode(t, f.expectResponse(4), "shutting_down")
	f.send(`{"id":5,"op":"open","adapter":"memory"}`)
	requireCode(t, f.expectResponse(5), "shutting_down")
	f.send(`{"id":6,"op":"shutdown","request":{"mode":"force"}}`)
	if answer := shutdownAnswer(t, f.expectResponse(6)); answer.Outcome != protocol.ShutdownStopping {
		t.Fatalf("force answered %+v, want stopping", answer)
	}
	f.stopsServing()
}

func TestGracefulShutdownWithARunStoreHoldsTheQueuedRunAndTheNextStartRedeliversIt(t *testing.T) {
	registry := serve.NewRegistry()
	if err := registry.Register("memory", base.NewMemory(base.Config{Clock: &testClock{}, IDs: &testIDs{}, JournalCapacity: 64})); err != nil {
		t.Fatal(err)
	}
	hub := serve.New(registry, serve.Options{StreamQueue: 64, Runs: binding.MemoryRuns()})
	openSession(t, hub, "busy")
	f := startFrontend(t, hub, Options{})
	admitted := func(id int) protocol.RunID {
		f.send(submitLine(t, id, "busy"))
		response := f.expectResponse(int64(id))
		requireOK(t, response)
		var admission protocol.MessageSubmitResponse
		if err := json.Unmarshal(response.Result, &admission); err != nil {
			t.Fatal(err)
		}
		return admission.RunID
	}
	running, queued := admitted(1), admitted(2)
	f.send(`{"id":3,"op":"shutdown","request":{"mode":"graceful"}}`)
	answer := shutdownAnswer(t, f.expectResponse(3))
	want := []protocol.ShutdownQueuedRun{{SessionID: "busy", RunID: queued}}
	if answer.Outcome != protocol.ShutdownDraining || len(answer.ActiveRuns) != 1 || !slices.Equal(answer.Held, want) || len(answer.Lost) != 0 {
		t.Fatalf("graceful shutdown answered %+v, want draining with one running and %+v held", answer, want)
	}
	cancel := requestEnvelope(t, "cancel-4", protocol.TypeRunCancelRequest, protocol.RunCancelRequest{SessionID: "busy", RunID: running}, "busy", string(running))
	f.send(fmt.Sprintf(`{"id":4,"op":"cancel","session_id":"busy","request":%s}`, cancel))
	requireOK(t, f.expectResponse(4))
	f.stopsServing()

	entry, err := hub.Session("busy")
	if err != nil {
		t.Fatal(err)
	}
	if err := entry.Close(context.Background()); err != nil {
		t.Fatal(err)
	}
	_, state, err := hub.Open(context.Background(), "memory", base.OpenRequest{SessionID: "busy", Participant: protocol.Participant{ID: serve.DefaultParticipant}, Reopen: true})
	if err != nil {
		t.Fatal(err)
	}
	if state.Recovery == nil || len(state.Recovery.RedeliveredRuns) != 1 || state.Recovery.RedeliveredRuns[0].PreviousRunID != queued {
		t.Fatalf("reopen recovery = %+v, want %s re-delivered", state.Recovery, queued)
	}
}

type queueOwningAdapter struct{ base.Adapter }

type queueOwningSession struct{ base.Session }

func (queueOwningSession) OwnsQueuedPrompts() bool { return true }

func (a queueOwningAdapter) Open(ctx context.Context, request base.OpenRequest) (base.Session, error) {
	session, err := a.Adapter.Open(ctx, request)
	if err != nil {
		return nil, err
	}
	return queueOwningSession{session}, nil
}

func TestGracefulShutdownListsAQueuedRunLostWhenTheHarnessOwnsTheQueueEvenWithARunStore(t *testing.T) {
	registry := serve.NewRegistry()
	if err := registry.Register("memory", queueOwningAdapter{base.NewMemory(base.Config{Clock: &testClock{}, IDs: &testIDs{}, JournalCapacity: 64})}); err != nil {
		t.Fatal(err)
	}
	hub := serve.New(registry, serve.Options{StreamQueue: 64, Runs: binding.MemoryRuns()})
	openSession(t, hub, "busy")
	f := startFrontend(t, hub, Options{})
	f.send(submitLine(t, 1, "busy"))
	requireOK(t, f.expectResponse(1))
	f.send(submitLine(t, 2, "busy"))
	requireOK(t, f.expectResponse(2))
	f.send(`{"id":3,"op":"shutdown","request":{"mode":"graceful"}}`)
	answer := shutdownAnswer(t, f.expectResponse(3))
	if answer.Outcome != protocol.ShutdownDraining || len(answer.Held) != 0 || len(answer.Lost) != 1 {
		t.Fatalf("graceful shutdown answered %+v, want draining with the queued run lost and none held", answer)
	}
	f.send(`{"id":4,"op":"shutdown","request":{"mode":"force"}}`)
	shutdownAnswer(t, f.expectResponse(4))
	f.stopsServing()
}

func TestShutdownRefusesAModeOtherThanGracefulOrForce(t *testing.T) {
	f := startFrontend(t, newTestHub(t, 64, 64), Options{})
	f.send(`{"id":1,"op":"shutdown","request":{"mode":"later"}}`)
	requireCode(t, f.expectResponse(1), "invalid_request")
	f.send(`{"id":2,"op":"shutdown","request":{"mode":"force","when":1}}`)
	requireCode(t, f.expectResponse(2), "invalid_request")
	f.send(`{"id":3,"op":"adapters"}`)
	requireOK(t, f.expectResponse(3))
	if err := f.finish(); err != nil {
		t.Fatalf("finish: %v", err)
	}
}

func TestGracefulShutdownEndsServingOnceTheDrainedRunSettles(t *testing.T) {
	hub := newTestHub(t, 64, 64)
	openSession(t, hub, "busy")
	f := startFrontend(t, hub, Options{})
	f.send(submitLine(t, 1, "busy"))
	admitted := f.expectResponse(1)
	requireOK(t, admitted)
	var admission protocol.MessageSubmitResponse
	if err := json.Unmarshal(admitted.Result, &admission); err != nil {
		t.Fatal(err)
	}
	f.send(`{"id":2,"op":"events","session_id":"busy"}`)
	requireOK(t, f.expectResponse(2))
	f.send(`{"id":3,"op":"shutdown","request":{"mode":"graceful"}}`)
	terminal, answered := false, false
	cancel := requestEnvelope(t, "cancel-4", protocol.TypeRunCancelRequest, protocol.RunCancelRequest{SessionID: "busy", RunID: admission.RunID}, "busy", string(admission.RunID))
	for !terminal || !answered {
		line := f.line()
		var shape struct {
			ID       int64             `json:"id"`
			Event    string            `json:"event"`
			Envelope protocol.Envelope `json:"envelope"`
		}
		if err := json.Unmarshal([]byte(line), &shape); err != nil {
			t.Fatalf("line %q: %v", line, err)
		}
		switch {
		case shape.Event == signalEnvelope && shape.Envelope.Type == protocol.TypeRunCancelled:
			terminal = true
		case shape.Event == "" && shape.ID == 3:
			if answer := shutdownAnswer(t, f.decodeResponse(line)); answer.Outcome != protocol.ShutdownDraining {
				t.Fatalf("graceful answered %+v, want draining", answer)
			}
			f.send(fmt.Sprintf(`{"id":4,"op":"cancel","session_id":"busy","request":%s}`, cancel))
		case shape.Event == "" && shape.ID == 4:
			requireOK(t, f.decodeResponse(line))
			answered = true
		}
	}
	f.stopsServing()
}

func TestADrainedShutdownWaitsForAttachedPumpsBeforeTeardown(t *testing.T) {
	run := newRunState(context.Background(), 0, 0, 0)
	attached, outcome, _ := run.attach(1)
	if outcome != admitted {
		t.Fatal("attach was refused")
	}
	returned := make(chan struct{})
	go func() { run.awaitPumps(5 * time.Second); close(returned) }()
	select {
	case <-returned:
		t.Fatal("awaitPumps returned while a pump was still attached")
	case <-time.After(10 * drainPoll):
	}
	run.detach(attached)
	select {
	case <-returned:
	case <-time.After(5 * time.Second):
		t.Fatal("awaitPumps did not return once the last pump detached")
	}
}

func TestEveryAcceptedShutdownEndsSubscriptionsOnceItFinishes(t *testing.T) {
	for _, mode := range []protocol.ShutdownMode{protocol.ShutdownGraceful, protocol.ShutdownForce} {
		st := newShutdownState()
		st.mode = mode
		if st.endsSubscriptions() {
			t.Fatalf("an unfinished %s shutdown ended subscriptions", mode)
		}
		st.finishLocked()
		if !st.endsSubscriptions() {
			t.Fatalf("a finished %s shutdown left its subscriptions to be cut off undelivered", mode)
		}
	}
	if newShutdownState().endsSubscriptions() {
		t.Fatal("serving with no shutdown accepted ended subscriptions")
	}
}

func TestAProgressProbeThatSeesTheDrainEndStillWaitsOnPumps(t *testing.T) {
	hub := newTestHub(t, 64, 64)
	openSession(t, hub, "busy")
	server, err := New(hub, Options{})
	if err != nil {
		t.Fatal(err)
	}
	server.stopping.mode = protocol.ShutdownGraceful
	server.stopping.watching = true
	if _, werr := server.shutdownOp(context.Background(), requestLine{Op: opShutdown}); werr != nil {
		t.Fatalf("progress probe refused: %+v", werr)
	}
	if !server.stopping.endsSubscriptions() {
		t.Fatal("a probe that finished a watched drain left its subscriptions to be cut off, so teardown would drop the pumps' terminals")
	}
}

func TestAFirstSignalStartsAGracefulShutdownAndASecondForcesIt(t *testing.T) {
	hub := newTestHub(t, 64, 64)
	openSession(t, hub, "busy")
	server, err := New(hub, Options{})
	if err != nil {
		t.Fatal(err)
	}
	entry, err := hub.Session("busy")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := entry.Submit(context.Background(), base.SubmitRequest{Request: protocol.MessageSubmitRequest{SessionID: "busy", Delivery: protocol.DeliveryAuto, Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("run")}}}}); err != nil {
		t.Fatal(err)
	}
	if _, took := server.Signal(context.Background(), 0); took {
		t.Fatal("no signal started a shutdown")
	}
	first, took := server.Signal(context.Background(), 1)
	if !took || first.Outcome != protocol.ShutdownDraining || len(first.ActiveRuns) != 1 {
		t.Fatalf("the first signal answered %+v (%v), want draining with the run", first, took)
	}
	if _, took := server.Signal(context.Background(), 1); took {
		t.Fatal("the same signal count started a second shutdown")
	}
	second, took := server.Signal(context.Background(), 2)
	if !took || second.Outcome != protocol.ShutdownStopping {
		t.Fatalf("the second signal answered %+v (%v), want stopping", second, took)
	}
	select {
	case <-server.stopping.done:
	default:
		t.Fatal("a forced shutdown did not complete")
	}
}

func TestASignalTakenBeforeRunStartsIsTheShutdownRunServes(t *testing.T) {
	server, err := New(newTestHub(t, 64, 64), Options{})
	if err != nil {
		t.Fatal(err)
	}
	if _, took := server.Signal(context.Background(), 1); !took {
		t.Fatal("the signal was not taken")
	}
	inReader, inWriter := io.Pipe()
	defer inWriter.Close()
	done := make(chan error, 1)
	go func() { done <- server.Run(context.Background(), inReader, io.Discard) }()
	select {
	case err := <-done:
		if err != nil {
			t.Fatalf("Run returned %v", err)
		}
	case <-time.After(10 * time.Second):
		t.Fatal("Run kept serving: it replaced the shutdown the signal had already started")
	}
}

func TestASignalDuringAGracefulShutdownTheHostAskedForStillReports(t *testing.T) {
	hub := newTestHub(t, 64, 64)
	openSession(t, hub, "busy")
	server, err := New(hub, Options{})
	if err != nil {
		t.Fatal(err)
	}
	entry, err := hub.Session("busy")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := entry.Submit(context.Background(), base.SubmitRequest{Request: protocol.MessageSubmitRequest{SessionID: "busy", Delivery: protocol.DeliveryAuto, Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("run")}}}}); err != nil {
		t.Fatal(err)
	}
	if _, werr := server.shutdownOp(context.Background(), requestLine{Op: opShutdown, Request: json.RawMessage(`{"mode":"graceful"}`)}); werr != nil {
		t.Fatal(werr)
	}
	answer, took := server.Signal(context.Background(), 1)
	if !took || answer.Outcome != protocol.ShutdownDraining || len(answer.ActiveRuns) != 1 {
		t.Fatalf("a signal during the host's graceful shutdown answered %+v (%v), want a draining report", answer, took)
	}
}

func TestEverySubscriptionHearsWhichShutdownBeganAndWhatItLost(t *testing.T) {
	hub := newTestHub(t, 64, 64)
	openSession(t, hub, "busy")
	openSession(t, hub, "watch")
	f := startFrontend(t, hub, Options{})
	f.send(submitLine(t, 1, "busy"))
	requireOK(t, f.expectResponse(1))
	f.send(submitLine(t, 2, "busy"))
	var queued protocol.MessageSubmitResponse
	if err := json.Unmarshal(f.expectResponse(2).Result, &queued); err != nil {
		t.Fatal(err)
	}
	heard := map[int64][]protocol.Envelope{}
	answered := map[int64]bool{}
	readUntil := func(done func() bool) {
		for !done() {
			line := f.line()
			var shape struct {
				ID       int64             `json:"id"`
				Event    string            `json:"event"`
				Sequence *uint64           `json:"sequence"`
				Envelope protocol.Envelope `json:"envelope"`
			}
			if err := json.Unmarshal([]byte(line), &shape); err != nil {
				t.Fatalf("line %q: %v", line, err)
			}
			if shape.Event == "" {
				answered[shape.ID] = true
				continue
			}
			if shape.Event != signalEnvelope || shape.Envelope.Type != protocol.TypeEndpointShutdownStarted {
				continue
			}
			if shape.Sequence != nil || shape.Envelope.Sequence != nil || shape.Envelope.SessionID != "" || shape.Envelope.RunID != "" {
				t.Fatalf("announcement %q carries a sequence, session or run", line)
			}
			heard[shape.ID] = append(heard[shape.ID], shape.Envelope)
		}
	}
	f.send(`{"id":3,"op":"events","session_id":"busy"}`)
	f.send(`{"id":4,"op":"events","session_id":"watch"}`)
	readUntil(func() bool { return answered[3] && answered[4] })
	for _, id := range []int64{5, 6} {
		f.send(fmt.Sprintf(`{"id":%d,"op":"shutdown","request":{"mode":"graceful"}}`, id))
		readUntil(func() bool { return answered[id] })
	}
	f.send(`{"id":7,"op":"shutdown","request":{"mode":"force"}}`)
	readUntil(func() bool { return len(heard[3]) >= 2 && len(heard[4]) >= 2 })
	want := []protocol.EndpointShutdownStarted{
		{Mode: protocol.ShutdownGraceful, Lost: []protocol.ShutdownQueuedRun{{SessionID: "busy", RunID: queued.RunID}}},
		{Mode: protocol.ShutdownForce},
	}
	for _, id := range []int64{3, 4} {
		for index, envelope := range heard[id] {
			var payload protocol.EndpointShutdownStarted
			if err := envelope.DecodePayload(&payload); err != nil {
				t.Fatal(err)
			}
			if fmt.Sprint(payload) != fmt.Sprint(want[index]) {
				t.Fatalf("subscription %d heard %+v as announcement %d, want %+v", id, payload, index, want[index])
			}
		}
	}
	go func() { _, _ = io.Copy(io.Discard, f.reader) }()
	f.stopsServing()
}

func TestShutdownAnnouncementDropsTheLostListToFit(t *testing.T) {
	hub := newTestHub(t, 64, 64)
	busy := openSessionEntry(t, hub, strings.Repeat("b", 100))
	openSession(t, hub, "watch")
	for range 2 {
		if _, err := busy.Submit(context.Background(), base.SubmitRequest{Request: protocol.MessageSubmitRequest{
			SessionID: busy.ID(), Delivery: protocol.DeliveryAuto,
			Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("run")}},
		}}); err != nil {
			t.Fatal(err)
		}
	}
	f := startFrontend(t, hub, Options{FrameLimit: minFrameLimit})
	t.Cleanup(func() { _ = f.stdin.Close() })
	f.send(`{"id":1,"op":"events","session_id":"watch"}`)
	requireOK(t, f.expectResponse(1))
	f.send(`{"id":2,"op":"shutdown","request":{"mode":"graceful"}}`)
	for _, mode := range []protocol.ShutdownMode{protocol.ShutdownGraceful, protocol.ShutdownForce} {
		for {
			line := f.line()
			if len(line) > minFrameLimit {
				t.Fatalf("wrote %d bytes with a %d-byte frame limit", len(line), minFrameLimit)
			}
			var event struct {
				ID       int64             `json:"id"`
				Event    string            `json:"event"`
				Envelope protocol.Envelope `json:"envelope"`
			}
			if err := json.Unmarshal([]byte(line), &event); err != nil {
				t.Fatal(err)
			}
			if event.Event == "" {
				if event.ID == 2 {
					f.send(`{"id":3,"op":"shutdown","request":{"mode":"force"}}`)
				}
				continue
			}
			var payload protocol.EndpointShutdownStarted
			if event.Envelope.Type != protocol.TypeEndpointShutdownStarted ||
				event.Envelope.DecodePayload(&payload) != nil || payload.Mode != mode ||
				len(payload.Held)+len(payload.Lost) != 0 {
				t.Fatalf("want a mode-only %s announcement, got %s", mode, line)
			}
			break
		}
	}
	go func() { _, _ = io.Copy(io.Discard, f.reader) }()
	f.stopsServing()
}

func TestAShutdownStillRunningWhenTheHostClosesInputIsStillAnnounced(t *testing.T) {
	hub := newTestHub(t, 64, 64)
	openSession(t, hub, "watch")
	server, err := New(hub, Options{})
	if err != nil {
		t.Fatal(err)
	}
	stdinReader, stdinWriter := io.Pipe()
	stdoutReader, stdoutWriter := io.Pipe()
	done := make(chan error, 1)
	go func() { done <- server.Run(context.Background(), stdinReader, stdoutWriter) }()
	f := &frontend{t: t, stdin: stdinWriter, reader: bufio.NewReader(stdoutReader), done: done}
	f.send(`{"id":1,"op":"events","session_id":"watch"}`)
	requireOK(t, f.expectResponse(1))
	held := server.stopState()
	held.admission.RLock()
	f.send(`{"id":2,"op":"shutdown"}`)
	if err := stdinWriter.Close(); err != nil {
		t.Fatal(err)
	}
	time.Sleep(200 * time.Millisecond)
	held.admission.RUnlock()
	for {
		var shape struct {
			ID       int64             `json:"id"`
			Event    string            `json:"event"`
			Envelope protocol.Envelope `json:"envelope"`
		}
		line := f.line()
		if err := json.Unmarshal([]byte(line), &shape); err != nil {
			t.Fatalf("line %q: %v", line, err)
		}
		if shape.ID == 1 && shape.Event == signalEnvelope && shape.Envelope.Type == protocol.TypeEndpointShutdownStarted {
			break
		}
	}
	go func() { _, _ = io.Copy(io.Discard, f.reader) }()
	f.stopsServing()
}
