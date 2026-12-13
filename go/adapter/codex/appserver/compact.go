package appserver

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/codex/appserver/internal/native"
	"github.com/lsm/oxap/go/adapter/codex/appserver/internal/rpc"
	"github.com/lsm/oxap/go/protocol"
)

func compactAdmission(req protocol.SessionCompactRequest, id protocol.SessionID, closed, busy bool) error {
	switch {
	case req.SessionID != id:
		return adapter.ErrInvalidSubmission
	case req.Delivery != "" && req.Delivery != protocol.DeliveryAuto:
		return &adapter.UnsupportedControlError{Feature: protocol.DeliveryKey(req.Delivery), Reason: adapter.ControlUnadvertised}
	case req.Focus != nil && !req.AllowsDegraded(protocol.FeatureSessionCompact):
		return &adapter.DegradedControlError{Feature: protocol.FeatureSessionCompact}
	case closed:
		return adapter.ErrSessionClosed
	case busy:
		return adapter.ErrRunActive
	case req.Continue:
		return &adapter.UnsupportedControlError{Feature: protocol.FeatureSessionCompact, Reason: adapter.ControlUnsatisfiable, Field: "continue"}
	}
	return nil
}

func (session *session) Compact(ctx context.Context, compact adapter.CompactRequest) (protocol.SessionCompactResponse, adapter.EventStream, error) {
	session.opMu.Lock()
	defer session.opMu.Unlock()
	var response protocol.SessionCompactResponse
	if err := ctx.Err(); err != nil {
		return response, nil, err
	}
	session.mu.Lock()
	id, model, base := session.state.SessionID, session.state.CurrentModelID, session.threadUsage
	err := compactAdmission(compact.Request, id, session.closed, session.active != nil)
	session.mu.Unlock()
	if err != nil {
		return response, nil, err
	}
	ctx, cancel := context.WithTimeout(ctx, nativeCallLimit)
	defer cancel()
	stream := make(chan adapter.Result, liveStreamCapacity+1)
	run := &runState{
		id: protocol.RunID(session.ids.NewID("run")), messageID: protocol.MessageID(session.ids.NewID("message")),
		model: model, usageBase: base, nextSequence: 1,
		compactStart: make(chan struct{}), compactAck: make(chan struct{}), cancelCompact: cancel,
		subscribers: []*subscriber{{stream: stream}},
	}
	err = session.startCompactTurn(ctx, run)
	if session.closed && !run.started {
		return response, nil, adapter.ErrSessionClosed
	}
	var rejected *rpc.RemoteError
	if errors.As(err, &rejected) {
		session.mu.Lock()
		session.active = nil
		session.mu.Unlock()
		return response, nil, err
	}
	if !run.started {
		_ = session.closeWithOpLock()
		if errors.Is(err, adapter.ErrSessionClosed) {
			return response, nil, err
		}
		return response, nil, fmt.Errorf("start Codex compaction: %w (%w)", err, adapter.ErrSessionClosed)
	}
	return protocol.SessionCompactResponse{
		SessionID: id, Accepted: true, SubmissionID: protocol.SubmissionID(session.ids.NewID("submission")),
		RequestedDelivery: protocol.DeliveryAuto, EffectiveDelivery: protocol.DeliveryStart, DeliveryResolution: "session_idle",
		Admission: protocol.AdmissionStarted, RunID: run.id, Status: protocol.RunRunning,
	}, stream, nil
}

func (run *runState) awaitingCompactTurn() bool {
	return run.compactStart != nil && !run.started
}

func (session *session) startCompactTurn(ctx context.Context, run *runState) error {
	session.mu.Lock()
	session.active = run
	session.mu.Unlock()
	session.opMu.Unlock()
	params := native.ThreadCompactParams{ThreadID: session.threadID}
	err := session.client.Call(ctx, native.MethodThreadCompact, params, &struct{}{})
	session.opMu.Lock()
	close(run.compactAck)
	run.compactAck = nil
	run.cancelCompact = nil
	if err != nil || session.closed {
		return err
	}
	session.opMu.Unlock()
	defer session.opMu.Lock()
	select {
	case <-run.compactStart:
		return nil
	case <-ctx.Done():
		return ctx.Err()
	case <-session.stop:
		return adapter.ErrSessionClosed
	case <-session.client.Done():
		return adapter.ErrSessionClosed
	}
}

func (session *session) startCompaction(run *runState, reason protocol.CompactionReason, item string) {
	run.compaction = protocol.CompactionID(session.ids.NewID("compaction"))
	run.compactItem = item
	_ = session.emit(run, protocol.TypeRunCompactionStarted, protocol.RunCompactionStartedPayload{SessionID: session.state.SessionID, RunID: run.id, CompactionID: run.compaction, Reason: reason}, false)
}

func (session *session) endCompaction(run *runState, outcome protocol.CompactionOutcome, failure *protocol.ProtocolError) {
	_ = session.emit(run, protocol.TypeRunCompactionEnded, protocol.RunCompactionEndedPayload{SessionID: session.state.SessionID, RunID: run.id, CompactionID: run.compaction, Outcome: outcome, Error: failure}, false)
	run.compaction, run.compactItem = "", ""
}

func (session *session) compactItemEvent(run *runState, method, item string) {
	switch {
	case item == "":
		return
	case method == native.MethodItemCompleted:
		if item == run.compactItem {
			session.endCompaction(run, protocol.CompactionCompleted, nil)
		}
	case run.compaction != "":
		if run.compactItem == "" {
			run.compactItem = item
		}
	case run.compactStart == nil:
		reason := protocol.CompactionThreshold
		if run.overflow {
			reason = protocol.CompactionOverflow
			run.overflow = false
		}
		session.startCompaction(run, reason, item)
	}
}

func contextOverflow(info json.RawMessage) bool {
	if string(info) == `"contextWindowExceeded"` {
		return true
	}
	var tags map[string]json.RawMessage
	return json.Unmarshal(info, &tags) == nil && tags["contextWindowExceeded"] != nil
}
