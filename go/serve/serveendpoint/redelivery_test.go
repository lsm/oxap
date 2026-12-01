package serveendpoint

import (
	"bufio"
	"context"
	"encoding/json"
	"io"
	"testing"
	"time"

	"github.com/lsm/oxap/go/binding"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/serve"
)

func TestAReopenWritesTheEventsOfTheRunThatCarriesARedeliveredPrompt(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	registry, err := serve.DefaultRegistry()
	if err != nil {
		t.Fatal(err)
	}
	runs := binding.MemoryRuns()
	hub := serve.New(registry, serve.Options{Runs: runs})
	server, err := New(hub, Options{Adapter: "memory", Shutdown: 2 * time.Second})
	if err != nil {
		t.Fatal(err)
	}
	inReader, inWriter := io.Pipe()
	outReader, outWriter := io.Pipe()
	go func() { _ = server.Run(ctx, inReader, outWriter) }()
	t.Cleanup(func() { _ = inWriter.Close(); _ = outReader.Close() })
	lines := make(chan protocol.Envelope, 64)
	go func() {
		reader := bufio.NewReader(outReader)
		for {
			text, err := reader.ReadString('\n')
			if err != nil {
				close(lines)
				return
			}
			var envelope protocol.Envelope
			if json.Unmarshal([]byte(text), &envelope) == nil {
				lines <- envelope
			}
		}
	}()
	await := func(want func(protocol.Envelope) bool, what string) protocol.Envelope {
		t.Helper()
		for {
			select {
			case envelope, open := <-lines:
				if !open {
					t.Fatalf("the endpoint stopped writing before %s", what)
				}
				if want(envelope) {
					return envelope
				}
			case <-ctx.Done():
				t.Fatalf("the endpoint never wrote %s", what)
			}
		}
	}
	send := func(line string) {
		t.Helper()
		if _, err := inWriter.Write([]byte(line + "\n")); err != nil {
			t.Fatal(err)
		}
	}

	send(requestLine(t, protocol.TypeSessionOpenRequest, "open", protocol.SessionOpenRequest{SessionID: "s1"}, ""))
	await(func(e protocol.Envelope) bool { return e.InReplyTo == "open" }, "the open response")
	entry, err := hub.Session("s1")
	if err != nil {
		t.Fatal(err)
	}
	if err := entry.Close(ctx); err != nil {
		t.Fatal(err)
	}
	prompt, err := json.Marshal(protocol.MessageSubmitRequest{SessionID: "s1", Delivery: protocol.DeliveryQueue,
		Messages: []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("kept")}}})
	if err != nil {
		t.Fatal(err)
	}
	if err := runs.AppendRun(ctx, binding.RunRecord{Action: binding.RunAdmitted, SessionID: "s1", RunID: "run-kept", Request: string(prompt)}); err != nil {
		t.Fatal(err)
	}

	send(requestLine(t, protocol.TypeSessionOpenRequest, "reopen", protocol.SessionOpenRequest{SessionID: "s1", Reopen: true}, ""))
	answer := await(func(e protocol.Envelope) bool { return e.InReplyTo == "reopen" }, "the reopen response")
	var state protocol.SessionState
	if err := answer.DecodePayload(&state); err != nil {
		t.Fatal(err)
	}
	if state.Recovery == nil || len(state.Recovery.RedeliveredRuns) != 1 {
		t.Fatalf("reopen = %s %+v, want one re-delivered prompt", answer.Type, state.Recovery)
	}
	carrier := state.Recovery.RedeliveredRuns[0].RunID
	started := await(func(e protocol.Envelope) bool { return e.RunID == carrier }, "an event of the carrying run")
	if started.Type != protocol.TypeRunStarted || started.Sequence == nil || *started.Sequence != 1 {
		t.Fatalf("first event of %s = %s seq %v, want run.started at sequence 1", carrier, started.Type, started.Sequence)
	}
}
