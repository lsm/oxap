package serve

import (
	"encoding/json"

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
