package serve

import (
	"context"
	"encoding/json"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/binding"
	"github.com/lsm/oxap/go/protocol"
)

func (s *Session) recordAdmitted(request protocol.MessageSubmitRequest, admission protocol.MessageSubmitResponse) {
	if s.recordRun == nil || admission.Admission == protocol.AdmissionSteered {
		return
	}
	record := binding.RunRecord{Action: binding.RunAdmitted, RunID: string(admission.RunID)}
	if admission.Admission == protocol.AdmissionQueued {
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
