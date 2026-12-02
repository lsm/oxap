package serveendpoint

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"io"
	"testing"
	"time"

	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/serve"
)

type liveEndpoint struct {
	t      *testing.T
	server *Server
	stdin  *io.PipeWriter
	out    *io.PipeWriter
	answer *bufio.Reader
	done   chan error
	seen   []protocol.Envelope
}

func startLiveEndpoint(t *testing.T) *liveEndpoint {
	t.Helper()
	registry, err := serve.DefaultRegistry()
	if err != nil {
		t.Fatal(err)
	}
	server, err := New(serve.New(registry, serve.Options{}), Options{Adapter: "memory", Shutdown: 2 * time.Second})
	if err != nil {
		t.Fatal(err)
	}
	inReader, inWriter := io.Pipe()
	outReader, outWriter := io.Pipe()
	done := make(chan error, 1)
	go func() { done <- server.Run(context.Background(), inReader, outWriter) }()
	t.Cleanup(func() { _ = inWriter.Close(); _ = outReader.Close() })
	return &liveEndpoint{t: t, server: server, stdin: inWriter, out: outWriter, answer: bufio.NewReader(outReader), done: done}
}

func (l *liveEndpoint) ask(line string, inReplyTo protocol.EnvelopeID) protocol.Envelope {
	l.t.Helper()
	if _, err := l.stdin.Write([]byte(line + "\n")); err != nil {
		l.t.Fatal(err)
	}
	for {
		envelope := l.next()
		if envelope.InReplyTo == inReplyTo {
			return envelope
		}
		l.seen = append(l.seen, envelope)
	}
}

func (l *liveEndpoint) next() protocol.Envelope {
	l.t.Helper()
	read := make(chan string, 1)
	go func() {
		text, _ := l.answer.ReadString('\n')
		read <- text
	}()
	var text string
	select {
	case text = <-read:
	case <-time.After(10 * time.Second):
		l.t.Fatal("the endpoint wrote nothing more")
	}
	var envelope protocol.Envelope
	if err := json.Unmarshal([]byte(text), &envelope); err != nil {
		l.t.Fatalf("line %q: %v", text, err)
	}
	return envelope
}

func (l *liveEndpoint) rest() []protocol.Envelope {
	l.t.Helper()
	read := make(chan []protocol.Envelope, 1)
	go func() {
		var envelopes []protocol.Envelope
		for {
			text, err := l.answer.ReadString('\n')
			if err != nil {
				read <- envelopes
				return
			}
			var envelope protocol.Envelope
			if json.Unmarshal([]byte(text), &envelope) == nil {
				envelopes = append(envelopes, envelope)
			}
		}
	}()
	select {
	case err := <-l.done:
		if err != nil {
			l.t.Fatalf("Run returned %v", err)
		}
	case <-time.After(10 * time.Second):
		l.t.Fatal("the endpoint kept serving after the shutdown completed")
	}
	_ = l.out.Close()
	return <-read
}

func (l *liveEndpoint) announcements(count int) []protocol.Envelope {
	l.t.Helper()
	var started []protocol.Envelope
	for _, envelope := range l.seen {
		if envelope.Type == protocol.TypeEndpointShutdownStarted {
			started = append(started, envelope)
		}
	}
	for len(started) < count {
		if envelope := l.next(); envelope.Type == protocol.TypeEndpointShutdownStarted {
			started = append(started, envelope)
		}
	}
	return started
}

func (l *liveEndpoint) stops() {
	l.t.Helper()
	go func() { _, _ = io.Copy(io.Discard, l.answer) }()
	select {
	case err := <-l.done:
		if err != nil {
			l.t.Fatalf("Run returned %v", err)
		}
	case <-time.After(10 * time.Second):
		l.t.Fatal("the endpoint kept serving after the shutdown completed")
	}
}

func shutdownOutcome(t *testing.T, envelope protocol.Envelope) protocol.EndpointShutdownResponse {
	t.Helper()
	if envelope.Type != protocol.TypeEndpointShutdownResponse {
		t.Fatalf("answered %s, want endpoint.shutdown.response", envelope.Type)
	}
	var answer protocol.EndpointShutdownResponse
	if err := envelope.DecodePayload(&answer); err != nil {
		t.Fatal(err)
	}
	return answer
}

func refusedCode(t *testing.T, envelope protocol.Envelope) string {
	t.Helper()
	var refused protocol.ErrorResponse
	if err := envelope.DecodePayload(&refused); err != nil {
		t.Fatal(err)
	}
	return refused.Error.Code
}

func TestAnEndpointShutdownWithNothingRunningStopsAtOnce(t *testing.T) {
	live := startLiveEndpoint(t)
	answer := shutdownOutcome(t, live.ask(requestLine(t, protocol.TypeEndpointShutdownRequest, "sd-1", protocol.EndpointShutdownRequest{}, ""), "sd-1"))
	if answer.Outcome != protocol.ShutdownStopping {
		t.Fatalf("idle shutdown answered %s, want stopping", answer.Outcome)
	}
	live.stops()
}

func TestAnEndpointShutdownAsksWhileARunIsActiveThenGracefulRefusesNewWorkAndForceStops(t *testing.T) {
	live := startLiveEndpoint(t)
	live.ask(requestLine(t, protocol.TypeSessionOpenRequest, "open-1", protocol.SessionOpenRequest{SessionID: "busy"}, "busy"), "open-1")
	live.ask(requestLine(t, protocol.TypeSessionMessageSubmitRequest, "submit-1", protocol.MessageSubmitRequest{
		SessionID: "busy", Delivery: protocol.DeliveryAuto,
		Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("go")}},
	}, "busy"), "submit-1")

	asked := shutdownOutcome(t, live.ask(requestLine(t, protocol.TypeEndpointShutdownRequest, "sd-1", protocol.EndpointShutdownRequest{}, ""), "sd-1"))
	if asked.Outcome != protocol.ShutdownChoose || len(asked.ActiveRuns) != 1 {
		t.Fatalf("shutdown with a run answered %+v, want choose listing it", asked)
	}
	graceful := shutdownOutcome(t, live.ask(requestLine(t, protocol.TypeEndpointShutdownRequest, "sd-2", protocol.EndpointShutdownRequest{Mode: protocol.ShutdownGraceful}, ""), "sd-2"))
	if graceful.Outcome != protocol.ShutdownDraining {
		t.Fatalf("graceful answered %s, want draining", graceful.Outcome)
	}
	refused := live.ask(requestLine(t, protocol.TypeSessionOpenRequest, "open-2", protocol.SessionOpenRequest{SessionID: "late"}, "late"), "open-2")
	if code := refusedCode(t, refused); code != "shutting_down" {
		t.Fatalf("an open after the shutdown was answered %s, want shutting_down", code)
	}
	forced := shutdownOutcome(t, live.ask(requestLine(t, protocol.TypeEndpointShutdownRequest, "sd-3", protocol.EndpointShutdownRequest{Mode: protocol.ShutdownForce}, ""), "sd-3"))
	if forced.Outcome != protocol.ShutdownStopping {
		t.Fatalf("force answered %s, want stopping", forced.Outcome)
	}
	live.stops()
}

func TestAnEndpointShutdownAnswerRepeatsTheRequestsCapabilityRevision(t *testing.T) {
	live := startLiveEndpoint(t)
	capabilities := live.ask(requestLine(t, protocol.TypeCapabilitiesRequest, "cap-1", map[string]any{}, ""), "cap-1")
	envelope, err := protocol.NewEnvelope(protocol.TypeEndpointShutdownRequest, "sd-1", protocol.EndpointShutdownRequest{})
	if err != nil {
		t.Fatal(err)
	}
	envelope.CapabilityRevision = capabilities.CapabilityRevision
	line, err := json.Marshal(envelope)
	if err != nil {
		t.Fatal(err)
	}
	answer := live.ask(string(line), "sd-1")
	if answer.CapabilityRevision != capabilities.CapabilityRevision {
		t.Fatalf("the shutdown answer cites revision %q, want the request's %q", answer.CapabilityRevision, capabilities.CapabilityRevision)
	}
}

func TestAnEndpointShutdownRefusesAModeOtherThanGracefulOrForce(t *testing.T) {
	live := startLiveEndpoint(t)
	refused := live.ask(requestLine(t, protocol.TypeEndpointShutdownRequest, "sd-1", map[string]string{"mode": "later"}, ""), "sd-1")
	if code := refusedCode(t, refused); code != "invalid_payload" {
		t.Fatalf("an unknown mode was answered %s, want invalid_payload", code)
	}
	if live.ask(requestLine(t, protocol.TypeCapabilitiesRequest, "cap-1", map[string]any{}, ""), "cap-1").Type != protocol.TypeCapabilitiesResponse {
		t.Fatal("the endpoint stopped serving after a refused shutdown")
	}
}

func TestAFirstSignalDrainsWhileStillReadingTheHostAndASecondForcesTheEndpointToStop(t *testing.T) {
	live := startLiveEndpoint(t)
	live.ask(requestLine(t, protocol.TypeSessionOpenRequest, "open-1", protocol.SessionOpenRequest{SessionID: "busy"}, "busy"), "open-1")
	live.ask(requestLine(t, protocol.TypeSessionMessageSubmitRequest, "submit-1", protocol.MessageSubmitRequest{
		SessionID: "busy", Delivery: protocol.DeliveryAuto,
		Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("go")}},
	}, "busy"), "submit-1")

	first, took := live.server.Signal(context.Background(), 1)
	if !took || first.Outcome != protocol.ShutdownDraining || len(first.ActiveRuns) != 1 {
		t.Fatalf("the first signal answered %+v (%v), want draining with the run", first, took)
	}
	refused := live.ask(requestLine(t, protocol.TypeSessionOpenRequest, "open-2", protocol.SessionOpenRequest{SessionID: "late"}, "late"), "open-2")
	if code := refusedCode(t, refused); code != "shutting_down" {
		t.Fatalf("an open while draining was answered %s, want shutting_down", code)
	}
	if _, took := live.server.Signal(context.Background(), 1); took {
		t.Fatal("the same signal count started a second shutdown")
	}
	second, took := live.server.Signal(context.Background(), 2)
	if !took || second.Outcome != protocol.ShutdownStopping {
		t.Fatalf("the second signal answered %+v (%v), want stopping", second, took)
	}
	live.stops()
}

func TestAShutdownIsAnnouncedOnceWhenGracefulIsAcceptedAndAgainWhenASignalForcesIt(t *testing.T) {
	live := startLiveEndpoint(t)
	live.ask(requestLine(t, protocol.TypeSessionOpenRequest, "open-1", protocol.SessionOpenRequest{SessionID: "busy"}, "busy"), "open-1")
	live.ask(requestLine(t, protocol.TypeSessionMessageSubmitRequest, "submit-1", protocol.MessageSubmitRequest{
		SessionID: "busy", Delivery: protocol.DeliveryAuto,
		Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("go")}},
	}, "busy"), "submit-1")

	for _, id := range []string{"sd-1", "sd-2"} {
		if answer := shutdownOutcome(t, live.ask(requestLine(t, protocol.TypeEndpointShutdownRequest, id, protocol.EndpointShutdownRequest{Mode: protocol.ShutdownGraceful}, ""), protocol.EnvelopeID(id))); answer.Outcome != protocol.ShutdownDraining {
			t.Fatalf("graceful %s answered %s, want draining", id, answer.Outcome)
		}
	}
	if _, took := live.server.Signal(context.Background(), 2); !took {
		t.Fatal("the forcing signal did not take")
	}
	started := live.announcements(2)
	for index, mode := range []protocol.ShutdownMode{protocol.ShutdownGraceful, protocol.ShutdownForce} {
		var payload protocol.EndpointShutdownStarted
		if err := started[index].DecodePayload(&payload); err != nil {
			t.Fatal(err)
		}
		if payload.Mode != mode || started[index].Sequence != nil || started[index].SessionID != "" || started[index].RunID != "" {
			t.Fatalf("announcement %d is %+v carrying %+v, want mode %s with no sequence, session or run", index, started[index], payload, mode)
		}
	}
	for _, envelope := range live.rest() {
		if envelope.Type == protocol.TypeEndpointShutdownStarted {
			t.Fatalf("the endpoint announced again after graceful and force: %+v", envelope)
		}
	}
}

func TestTwoSignalsBeforeTheServingLoopWakesAnnounceGracefulThenForce(t *testing.T) {
	registry, err := serve.DefaultRegistry()
	if err != nil {
		t.Fatal(err)
	}
	server, err := New(serve.New(registry, serve.Options{}), Options{Adapter: "memory", Shutdown: 2 * time.Second})
	if err != nil {
		t.Fatal(err)
	}
	for count := 1; count <= 2; count++ {
		if _, took := server.Signal(context.Background(), count); !took {
			t.Fatalf("signal %d did not take", count)
		}
	}
	in, hold := io.Pipe()
	defer hold.Close()
	var out bytes.Buffer
	if err := server.Run(context.Background(), in, &out); err != nil {
		t.Fatalf("Run returned %v", err)
	}
	var modes []protocol.ShutdownMode
	for _, line := range bytes.Split(bytes.TrimSpace(out.Bytes()), []byte("\n")) {
		var envelope protocol.Envelope
		if err := json.Unmarshal(line, &envelope); err != nil {
			t.Fatalf("line %q: %v", line, err)
		}
		var payload protocol.EndpointShutdownStarted
		if err := envelope.DecodePayload(&payload); err != nil || envelope.Type != protocol.TypeEndpointShutdownStarted {
			t.Fatalf("wrote %q, want only shutdown announcements", line)
		}
		modes = append(modes, payload.Mode)
	}
	if len(modes) != 2 || modes[0] != protocol.ShutdownGraceful || modes[1] != protocol.ShutdownForce {
		t.Fatalf("announced %v, want graceful then force", modes)
	}
}
