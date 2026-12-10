package serve

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"sync/atomic"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/protocol"
)

func AskedShutdown(raw json.RawMessage) (protocol.ShutdownMode, bool) {
	if len(bytes.TrimSpace(raw)) == 0 || bytes.Equal(bytes.TrimSpace(raw), []byte("null")) {
		return "", true
	}
	var asked struct {
		Mode *protocol.ShutdownMode `json:"mode"`
	}
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(&asked); err != nil {
		return "", false
	}
	if asked.Mode == nil {
		return "", true
	}
	switch *asked.Mode {
	case protocol.ShutdownGraceful, protocol.ShutdownForce:
		return *asked.Mode, true
	}
	return "", false
}

func (h *Hub) NonterminalRuns(ctx context.Context) []protocol.ShutdownRun {
	runs := []protocol.ShutdownRun{}
	for _, status := range h.Sessions(ctx) {
		for _, run := range status.ActiveRuns {
			runs = append(runs, protocol.ShutdownRun{SessionID: status.SessionID, RunID: run.RunID, Status: run.Status, PendingInteractions: run.PendingInteractions})
		}
		if len(status.ActiveRuns) > 0 || status.ActiveRunID == "" {
			continue
		}
		state := protocol.RunRunning
		switch status.Status {
		case protocol.SessionQueued:
			state = protocol.RunQueued
		case protocol.SessionWaitingForInput:
			state = protocol.RunWaitingForInput
		}
		runs = append(runs, protocol.ShutdownRun{SessionID: status.SessionID, RunID: status.ActiveRunID, Status: state})
	}
	return runs
}

func (h *Hub) CancelQueued(ctx context.Context, run protocol.ShutdownRun) bool {
	entry, err := h.Session(run.SessionID)
	if err != nil {
		return false
	}
	if h.holdsQueued(entry) {
		entry.holding.Store(run.RunID, true)
	}
	if _, err = entry.Cancel(ctx, run.RunID); err != nil {
		entry.holding.Delete(run.RunID)
		return false
	}
	return true
}

func (h *Hub) holdsQueued(entry *Session) bool {
	owner, owned := entry.session.(base.QueueOwner)
	return h.runStore != nil && !(owned && owner.OwnsQueuedPrompts())
}

func (h *Hub) Stopped(stopped []protocol.ShutdownQueuedRun) (held, lost []protocol.ShutdownQueuedRun) {
	for _, run := range stopped {
		if entry, err := h.Session(run.SessionID); err == nil && h.holdsQueued(entry) {
			held = append(held, run)
			continue
		}
		lost = append(lost, run)
	}
	return held, lost
}

var announcements atomic.Uint64

func ShutdownStarted(started protocol.EndpointShutdownStarted) (protocol.Envelope, error) {
	return protocol.NewEnvelope(protocol.TypeEndpointShutdownStarted, protocol.EnvelopeID(fmt.Sprintf("oxap-shutdown-%d", announcements.Add(1))), started)
}

func (h *Hub) AnnounceShutdown(started protocol.EndpointShutdownStarted) {
	envelope, err := ShutdownStarted(started)
	if err != nil {
		return
	}
	for _, entry := range h.sessions.list() {
		entry.publish(envelope)
	}
}
