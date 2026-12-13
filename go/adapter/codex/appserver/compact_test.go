package appserver

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/codex/appserver/internal/native"
	"github.com/lsm/oxap/go/adapter/codex/appserver/internal/rpc"
	"github.com/lsm/oxap/go/protocol"
)

func TestCompactTracksTheMatchingItemThroughSettlement(t *testing.T) {
	for _, tc := range []struct {
		name     string
		finish   bool
		cancel   bool
		outcome  protocol.CompactionOutcome
		terminal protocol.EnvelopeType
	}{
		{"completed", true, false, protocol.CompactionCompleted, protocol.TypeRunCompleted},
		{"missing completion", false, false, protocol.CompactionFailed, protocol.TypeRunFailed},
		{"cancel before replacement", false, true, protocol.CompactionCancelled, protocol.TypeRunCancelled},
		{"cancel after replacement", true, true, protocol.CompactionCompleted, protocol.TypeRunCancelled},
	} {
		t.Run(tc.name, func(t *testing.T) {
			client, s, descriptor := openFake(t)
			defer s.Close(t.Context())
			ctx, cancel := context.WithTimeout(t.Context(), time.Second)
			defer cancel()
			reply, stream, err := s.(adapter.Compactor).Compact(ctx, adapter.CompactRequest{Request: protocol.SessionCompactRequest{SessionID: "session-1", Focus: protocol.ControlValue("history"), AllowDegradedFeatures: []string{protocol.FeatureSessionCompact}}})
			if err != nil {
				t.Fatal(err)
			}
			if err := s.Close(ctx); !errors.Is(err, adapter.ErrRunActive) {
				t.Fatalf("close after admission: %v", err)
			}
			first := conversationEvent(t, stream, protocol.TypeRunStarted)
			if first.RunID != reply.RunID || first.CapabilityRevision != descriptor.CapabilityRevision {
				t.Fatal(first)
			}
			var start protocol.RunCompactionStartedPayload
			started := conversationEvent(t, stream, protocol.TypeRunCompactionStarted)
			if err := started.DecodePayload(&start); err != nil || start.Reason != protocol.CompactionRequested {
				t.Fatal(start, err)
			}
			item := native.ItemNotification{ThreadID: client.threadID, TurnID: client.turnID, Item: native.Item{Type: "contextCompaction", ID: "replace"}}
			client.send(t, "item/started", item)
			wrong := item
			wrong.Item.ID = "other"
			client.send(t, "item/completed", wrong)
			if tc.finish {
				client.send(t, "item/completed", item)
			}
			status := native.TurnCompleted
			if tc.cancel {
				if _, err := s.Cancel(ctx, reply.RunID); err != nil {
					t.Fatal(err)
				}
				status = native.TurnInterrupted
			}
			client.send(t, "turn/completed", native.TurnCompletedNotification{ThreadID: client.threadID, Turn: native.Turn{ID: client.turnID, Status: status}})
			events := drainClosed(t, stream)
			if len(events) < 2 || events[len(events)-1].Type != tc.terminal {
				t.Fatal(events)
			}
			var end protocol.RunCompactionEndedPayload
			count := 0
			for _, event := range events {
				if event.Type == protocol.TypeRunCompactionEnded {
					count++
					if err := event.DecodePayload(&end); err != nil {
						t.Fatal(err)
					}
				}
			}
			if count != 1 || end.CompactionID != start.CompactionID || end.Outcome != tc.outcome || (end.Error != nil) != (tc.outcome == protocol.CompactionFailed) {
				t.Fatal(events)
			}
		})
	}
}

func TestCompactMissingTurnClosesSession(t *testing.T) {
	client, s, _ := openFake(t)
	client.turnID = ""
	ctx, cancel := context.WithTimeout(t.Context(), 100*time.Millisecond)
	defer cancel()
	_, _, err := s.(adapter.Compactor).Compact(ctx, adapter.CompactRequest{Request: protocol.SessionCompactRequest{SessionID: "session-1"}})
	if !errors.Is(err, context.DeadlineExceeded) || !errors.Is(err, adapter.ErrSessionClosed) {
		t.Fatal(err)
	}
	if _, err := s.State(t.Context()); !errors.Is(err, adapter.ErrSessionClosed) {
		t.Fatalf("session still usable: %v", err)
	}
}

func TestInterruptCancelsToolBeforeEndingAutomaticCompaction(t *testing.T) {
	client, s, _ := openFake(t)
	defer s.Close(t.Context())
	admission, stream := submitFake(t, s)
	client.send(t, native.MethodTurnStarted, native.TurnStartedNotification{ThreadID: client.threadID, Turn: native.Turn{ID: client.turnID, Status: native.TurnInProgress}})
	for _, item := range []native.Item{
		{Type: "commandExecution", ID: "command", Command: "pwd"},
		{Type: "contextCompaction", ID: "replace"},
	} {
		client.send(t, native.MethodItemStarted, native.ItemNotification{ThreadID: client.threadID, TurnID: client.turnID, Item: item})
	}
	conversationEvent(t, stream, protocol.TypeRunStarted)
	conversationEvent(t, stream, protocol.TypeActionCallRequested)
	conversationEvent(t, stream, protocol.TypeActionCallStarted)
	conversationEvent(t, stream, protocol.TypeRunCompactionStarted)
	if _, err := s.Cancel(t.Context(), admission.RunID); err != nil {
		t.Fatal(err)
	}
	conversationEvent(t, stream, protocol.TypeRunStatusUpdated)
	client.send(t, native.MethodTurnCompleted, native.TurnCompletedNotification{ThreadID: client.threadID, Turn: native.Turn{ID: client.turnID, Status: native.TurnInterrupted}})
	conversationEvent(t, stream, protocol.TypeActionCallCancelled)
	conversationEvent(t, stream, protocol.TypeRunCompactionEnded)
	conversationEvent(t, stream, protocol.TypeRunCancelled)
}

func TestCloseWhileWaitingForCompactTurn(t *testing.T) {
	checkCompactClose(t, false)
}

func TestCloseWhileWaitingForCompactAcknowledgement(t *testing.T) {
	checkCompactClose(t, true)
}

func checkCompactClose(t *testing.T, withholdAck bool) {
	t.Helper()
	client, s, _ := openFake(t)
	client.turnID = ""
	client.compactCalled = make(chan struct{})
	client.withholdAck = withholdAck
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	result := make(chan error, 1)
	go func() {
		_, _, err := s.(adapter.Compactor).Compact(ctx, adapter.CompactRequest{Request: protocol.SessionCompactRequest{SessionID: "session-1"}})
		result <- err
	}()
	select {
	case <-client.compactCalled:
	case <-ctx.Done():
		t.Fatal(ctx.Err())
	}
	if _, _, err := s.Submit(ctx, adapter.SubmitRequest{Request: fakeSubmit}); !errors.Is(err, adapter.ErrRunActive) {
		t.Fatalf("submit during compaction startup: %v", err)
	}
	closeCtx, stop := context.WithTimeout(ctx, time.Second)
	defer stop()
	if err := s.Close(closeCtx); err != nil {
		t.Fatal(err)
	}
	select {
	case err := <-result:
		if closeCtx.Err() != nil {
			t.Fatal(closeCtx.Err())
		}
		if !errors.Is(err, adapter.ErrSessionClosed) || errors.Is(err, context.DeadlineExceeded) {
			t.Fatal(err)
		}
	case <-ctx.Done():
		t.Fatal(ctx.Err())
	}
}

func TestCompactRejectionReleasesSession(t *testing.T) {
	client, s, _ := openFake(t)
	defer s.Close(t.Context())
	client.compactErr = &rpc.RemoteError{Object: rpc.ErrorObject{Code: -32602, Message: "rejected"}}
	_, _, err := s.(adapter.Compactor).Compact(t.Context(), adapter.CompactRequest{Request: protocol.SessionCompactRequest{SessionID: "session-1"}})
	if !errors.Is(err, client.compactErr) {
		t.Fatal(err)
	}
	_, stream := submitFake(t, s)
	client.send(t, native.MethodTurnCompleted, native.TurnCompletedNotification{ThreadID: client.threadID, Turn: native.Turn{ID: client.turnID, Status: native.TurnFailed}})
	conversationEvent(t, stream, protocol.TypeRunFailed)
}
