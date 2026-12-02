package serve

import (
	"context"
	"encoding/json"
	"fmt"
	"slices"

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
		if _, held := s.holding.LoadAndDelete(envelope.RunID); held {
			return
		}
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

type UnknownWithdrawalError struct {
	RunID protocol.RunID
}

func (e *UnknownWithdrawalError) Error() string {
	return fmt.Sprintf("withdraw_held names %q, which carries no prompt this hub would re-deliver", e.RunID)
}
func (e *UnknownWithdrawalError) Unwrap() error { return base.ErrInvalidRequest }

func withdrawals(leftOpen []binding.OpenRun, named []protocol.RunID) (map[string]bool, error) {
	withdraw := make(map[string]bool, len(named))
	for _, id := range named {
		index := slices.IndexFunc(leftOpen, func(run binding.OpenRun) bool {
			return !run.Started && run.Request != "" && (run.RunID == string(id) || run.Root == string(id))
		})
		if index < 0 {
			return nil, &UnknownWithdrawalError{RunID: id}
		}
		withdraw[leftOpen[index].RunID] = true
	}
	return withdraw, nil
}

func (h *Hub) settleHeld(ctx context.Context, entry *Session, runID string) error {
	record := binding.RunRecord{Action: binding.RunSettled, TimeMS: h.now(), SessionID: string(entry.id), RunID: runID}
	return h.runStore.AppendRun(context.WithoutCancel(ctx), record)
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
	leftOpen, withdraw := entry.leftOpen, entry.withdraw
	entry.leftOpen, entry.withdraw = nil, nil
	var redelivered []protocol.RedeliveredRun
	queued := 0
	owner, owned := entry.session.(base.QueueOwner)
	for _, run := range leftOpen {
		if run.Started || run.Request == "" {
			continue
		}
		if owned && owner.OwnsQueuedPrompts() {
			if err := h.settleHeld(ctx, entry, run.RunID); err != nil {
				h.logger.Printf("runs: leaving %s for %s to the harness: %v", run.RunID, entry.id, err)
			}
			continue
		}
		if withdraw[run.RunID] {
			if err := h.settleHeld(ctx, entry, run.RunID); err != nil {
				h.logger.Printf("runs: withdrawing %s for %s, held for the next reopen: %v", run.RunID, entry.id, err)
				continue
			}
			redelivered = append(redelivered, protocol.RedeliveredRun{PreviousRunID: protocol.RunID(run.RunID), RootRunID: protocol.RunID(run.Root), Withdrawn: true})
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
		queued++
		position := queued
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
	if queued > 0 {
		state.Status = protocol.SessionQueued
	}
	return state
}
