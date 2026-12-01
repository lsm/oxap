package serve

import (
	"context"
	"encoding/json"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/binding"
	"github.com/lsm/oxap/go/protocol"
)

func (s *Session) recordAdmitted(request protocol.MessageSubmitRequest, admission protocol.MessageSubmitResponse, replaces string) {
	if s.recordRun == nil || admission.Admission == protocol.AdmissionSteered {
		return
	}
	record := binding.RunRecord{Action: binding.RunAdmitted, RunID: string(admission.RunID), Replaces: replaces}
	if admission.Admission == protocol.AdmissionQueued || replaces != "" {
		if encoded, err := json.Marshal(request); err == nil {
			record.Request = string(encoded)
		}
	}
	s.recordRun(record)
}

func (s *Session) recordRunEvent(envelope protocol.Envelope) {
	if s.recordRun == nil || envelope.RunID == "" {
		return
	}
	switch envelope.Type {
	case protocol.TypeRunStarted:
		s.recordRun(binding.RunRecord{Action: binding.RunStarted, RunID: string(envelope.RunID)})
	case protocol.TypeRunCompleted, protocol.TypeRunFailed, protocol.TypeRunCancelled:
		s.recordRun(binding.RunRecord{Action: binding.RunSettled, RunID: string(envelope.RunID)})
	}
}

func (s *Session) holdAdmission() func() {
	if s.recordRun == nil {
		return func() {}
	}
	s.admitMu.Lock()
	return s.admitMu.Unlock
}

func (h *Hub) leftOpen(ctx context.Context, request base.OpenRequest) ([]binding.OpenRun, error) {
	if !request.Reopen || h.runStore == nil {
		return nil, nil
	}
	return h.runStore.OpenRuns(ctx, string(request.SessionID))
}

func (h *Hub) settleInterrupted(ctx context.Context, id protocol.SessionID, leftOpen []binding.OpenRun, state protocol.SessionState) protocol.SessionState {
	var interrupted []protocol.InterruptedRun
	for _, run := range leftOpen {
		if !run.Started {
			continue
		}
		record := binding.RunRecord{Action: binding.RunSettled, TimeMS: h.now(), SessionID: string(id), RunID: run.RunID}
		if err := h.runStore.AppendRun(context.WithoutCancel(ctx), record); err != nil {
			h.logger.Printf("runs: settling interrupted %s for %s: %v", run.RunID, id, err)
		}
		interrupted = append(interrupted, protocol.InterruptedRun{RunID: protocol.RunID(run.RunID), Cause: protocol.InterruptedByRestart, SettledBy: protocol.SettledByInferred})
	}
	if len(interrupted) == 0 {
		return state
	}
	recovery := protocol.RecoveryMetadata{Recovered: true}
	if state.Recovery != nil {
		recovery = *state.Recovery
	}
	recovery.InterruptedRuns = append(append([]protocol.InterruptedRun(nil), recovery.InterruptedRuns...), interrupted...)
	state.Recovery = &recovery
	return state
}

func (h *Hub) Redeliver(ctx context.Context, entry *Session, state protocol.SessionState, follow func() (func(protocol.RunID), error)) protocol.SessionState {
	leftOpen := entry.leftOpen
	entry.leftOpen = nil
	var redelivered []protocol.RedeliveredRun
	owner, owned := entry.session.(base.QueueOwner)
	for _, run := range leftOpen {
		if run.Started || run.Request == "" {
			continue
		}
		if owned && owner.OwnsQueuedPrompts() {
			record := binding.RunRecord{Action: binding.RunSettled, TimeMS: h.now(), SessionID: string(entry.id), RunID: run.RunID}
			if err := h.runStore.AppendRun(context.WithoutCancel(ctx), record); err != nil {
				h.logger.Printf("runs: leaving %s for %s to the harness: %v", run.RunID, entry.id, err)
			}
			continue
		}
		var request protocol.MessageSubmitRequest
		if err := json.Unmarshal([]byte(run.Request), &request); err != nil {
			h.logger.Printf("runs: reading the prompt of %s for %s: %v", run.RunID, entry.id, err)
			continue
		}
		request.SessionID = entry.id
		followed := func(protocol.RunID) {}
		if follow != nil {
			bind, err := follow()
			if err != nil {
				h.logger.Printf("runs: following %s for %s: %v", run.RunID, entry.id, err)
				continue
			}
			followed = bind
		}
		admission, err := entry.submit(context.WithoutCancel(ctx), base.SubmitRequest{Request: request}, run.RunID)
		followed(admission.RunID)
		if err != nil {
			h.logger.Printf("runs: re-delivering %s for %s: %v", run.RunID, entry.id, err)
			continue
		}
		position := len(redelivered) + 1
		state.ActiveRuns = append(state.ActiveRuns, protocol.ActiveRun{RunID: admission.RunID, Status: protocol.RunQueued, Relationship: protocol.RelationshipPrimary, QueuePosition: &position})
		redelivered = append(redelivered, protocol.RedeliveredRun{PreviousRunID: protocol.RunID(run.RunID), RunID: admission.RunID, RootRunID: protocol.RunID(run.Root)})
	}
	if len(redelivered) == 0 {
		return state
	}
	recovery := protocol.RecoveryMetadata{Recovered: true}
	if state.Recovery != nil {
		recovery = *state.Recovery
	}
	recovery.RedeliveredRuns = append(append([]protocol.RedeliveredRun(nil), recovery.RedeliveredRuns...), redelivered...)
	state.Recovery = &recovery
	state.Status = protocol.SessionQueued
	return state
}
