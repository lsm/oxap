package servestdio

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"
	"testing"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/serve"
)

func TestSessionEventFramingPreservesRunCursor(t *testing.T) {
	sequence := uint64(9)
	event := protocol.Envelope{Type: protocol.TypeSessionTaskStarted, SessionID: "s", Sequence: &sequence, Payload: []byte(`{}`)}
	raw, err := json.Marshal(event)
	if err != nil {
		t.Fatal(err)
	}
	line, err := json.Marshal(envelopeLine{Event: signalEnvelope, ID: 1, SessionID: "s", Sequence: runEventSequence(event), Envelope: raw})
	if err != nil {
		t.Fatal(err)
	}
	var parsed map[string]json.RawMessage
	if err := json.Unmarshal(line, &parsed); err != nil {
		t.Fatal(err)
	}
	if _, ok := parsed["sequence"]; ok {
		t.Fatalf("outer sequence on session event: %s", line)
	}
	if !strings.Contains(string(parsed["envelope"]), `"sequence":9`) {
		t.Fatalf("missing session sequence: %s", line)
	}
	cursor := runCursor{run: "r", sequence: 4}
	if got := cursor.advance(event); got != cursor {
		t.Fatalf("cursor: %+v, want %+v", got, cursor)
	}
	event.RunID = "r"
	if got := runEventSequence(event); got == nil || *got != 9 {
		t.Fatalf("run sequence: %v", got)
	}
}

type sessionOnlyAdapter struct{ session *sessionOnlySource }
type sessionOnlySource struct {
	base.Session
	events chan base.Result
}

func (a sessionOnlyAdapter) Probe(context.Context) (base.Descriptor, error) {
	return base.Descriptor{Capabilities: protocol.CapabilityDescriptor{Endpoint: protocol.EndpointDescriptor{ID: "events"}}, CapabilityRevision: "test"}, nil
}
func (a sessionOnlyAdapter) Open(context.Context, base.OpenRequest) (base.Session, error) {
	return a.session, nil
}
func (s *sessionOnlySource) SessionEvents() base.EventStream { return s.events }
func (s *sessionOnlySource) State(context.Context) (protocol.SessionState, error) {
	return protocol.SessionState{SessionID: "s", Status: protocol.SessionIdle}, nil
}
func (s *sessionOnlySource) Close(context.Context) error { return nil }

func TestSessionEventStdioDeliveryAndUnframeableRecovery(t *testing.T) {
	source := &sessionOnlySource{events: make(chan base.Result, 2)}
	registry := serve.NewRegistry()
	if err := registry.Register("events", sessionOnlyAdapter{source}); err != nil {
		t.Fatal(err)
	}
	hub := serve.New(registry, serve.Options{})
	if _, _, err := hub.Open(context.Background(), "events", base.OpenRequest{SessionID: "s"}); err != nil {
		t.Fatal(err)
	}
	defer hub.CloseSessions(context.Background())
	f := startFrontend(t, hub, Options{FrameLimit: 800})
	f.send(`{"id":1,"op":"events","session_id":"s"}`)
	if response := f.expectResponse(1); !response.OK {
		t.Fatalf("subscribe: %+v", response.Error)
	}
	event, err := protocol.NewEnvelope(protocol.TypeSessionTaskStarted, "e1", map[string]any{"task_id": "t"})
	if err != nil {
		t.Fatal(err)
	}
	event.SessionID = "s"
	source.events <- base.Result{Envelope: event}
	first := f.expectSignal(1, signalEnvelope)
	if first.Sequence != nil {
		t.Fatalf("session event has outer cursor: %+v", first)
	}
	large, err := protocol.NewEnvelope(protocol.TypeSessionTaskEnded, "e2", map[string]any{"summary": strings.Repeat("x", 1200)})
	if err != nil {
		t.Fatal(err)
	}
	large.SessionID = "s"
	source.events <- base.Result{Envelope: large}
	var ending struct {
		Event    string `json:"event"`
		RunID    string `json:"run_id"`
		Sequence uint64 `json:"sequence"`
		Message  string `json:"message"`
	}
	if err := json.Unmarshal([]byte(f.line()), &ending); err != nil {
		t.Fatal(err)
	}
	if ending.Event != signalStreamFailed || ending.RunID != "" || ending.Sequence != 0 || !strings.Contains(ending.Message, "read state") {
		t.Fatalf("ending: %+v", ending)
	}
	if err := f.finish(); err != nil {
		t.Fatal(err)
	}
}

func TestUnframeableSessionEventResumesAtTheDeliveredRunCursor(t *testing.T) {
	hub := newTestHub(t, 64, 64)
	session := openSessionEntry(t, hub, "task-events")
	run, terminal := runToCompletion(t, hub, session)
	f := startFrontend(t, hub, Options{FrameLimit: 800})
	f.send(fmt.Sprintf(`{"id":1,"op":"events","session_id":"task-events","run_id":%q,"after":%d}`, run, terminal-1))
	requireOK(t, f.expectResponse(1))
	last := f.expectSignal(1, signalEnvelope)
	if last.Sequence == nil || *last.Sequence != terminal {
		t.Fatalf("expected run cursor %d, got %+v", terminal, last)
	}

	publish := func(kind protocol.EnvelopeType, id protocol.EnvelopeID, taskID string) {
		t.Helper()
		event, err := protocol.NewEnvelope(kind, id, struct {
			TaskID string `json:"task_id"`
		}{taskID})
		if err != nil {
			t.Fatal(err)
		}
		event.SessionID = session.ID()
		if err := session.PublishSessionEvent(event); err != nil {
			t.Fatal(err)
		}
	}
	publish(protocol.TypeSessionTaskStarted, "task-started", "t")
	if start := f.expectSignal(1, signalEnvelope); start.Sequence != nil {
		t.Fatalf("session event has an outer run cursor: %+v", start)
	}
	publish(protocol.TypeSessionTaskEnded, "oversized", strings.Repeat("x", 1200))
	var ending frameLimitLine
	if err := json.Unmarshal([]byte(f.line()), &ending); err != nil {
		t.Fatal(err)
	}
	if ending.Event != signalFrameLimit || ending.ID != 1 || ending.SessionID != string(session.ID()) ||
		ending.RunID != string(run) || ending.Sequence != terminal || !strings.Contains(ending.Message, "read state") {
		t.Fatalf("ending did not preserve run %q at %d: %+v", run, terminal, ending)
	}

	f.send(fmt.Sprintf(`{"id":2,"op":"events","session_id":%q,"run_id":%q,"after":%d}`, ending.SessionID, ending.RunID, ending.Sequence))
	requireOK(t, f.expectResponse(2))
	publish(protocol.TypeSessionTaskStarted, "next-task", "u")
	next := f.expectSignal(2, signalEnvelope)
	envelope, err := protocol.ParseEnvelope(next.Envelope)
	if err != nil {
		t.Fatal(err)
	}
	if envelope.ID != "next-task" || next.Sequence != nil {
		t.Fatalf("resume must begin with the next live event, got %s", next.Envelope)
	}
	if err := f.finish(); err != nil {
		t.Fatal(err)
	}
}
