package servestdio

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"time"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/binding"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/serve"
)

const (
	opOpen         = "open"
	opEvents       = "events"
	opUnsubscribe  = "unsubscribe"
	opAdapters     = "adapters"
	opCapabilities = "capabilities"
	opSessions     = "sessions"
	opHistory      = "history"
	opState        = "state"
	opModels       = "models"
	opSubmit       = "submit"
	opResolve      = "resolve"
	opCancel       = "cancel"
	opTaskOutput   = "task_output"
	opSettings     = "settings"
	opModelSwitch  = protocol.FeatureSessionModelSwitch
	opClose        = "close"
	opTools        = "tools"
	opSkills       = "skills"

	opWorkList         = "work.list"
	opWorkStatus       = "work.status"
	opWorkStart        = "work.start"
	opWorkSend         = "work.send"
	opWorkStop         = "work.stop"
	opWorkRead         = "work.read"
	opTranscript       = "transcript"
	opWorkCapabilities = "work.capabilities"
)

const (
	signalEnvelope      = "envelope"
	signalOverflow      = "oxap-overflow"
	signalReplayGap     = "oxap-replay-gap"
	signalSessionClosed = "oxap-session-closed"
	signalStreamFailed  = "oxap-stream-failed"
	signalFrameLimit    = "oxap-frame-limit"
	signalSubscribed    = "oxap-subscribed"
)

type envelopeLine struct {
	Event     string          `json:"event"`
	ID        int64           `json:"id"`
	SessionID string          `json:"session_id"`
	Sequence  *uint64         `json:"sequence,omitempty"`
	Envelope  json.RawMessage `json:"envelope"`
}

type overflowLine struct {
	Event        string `json:"event"`
	ID           int64  `json:"id"`
	SessionID    string `json:"session_id,omitempty"`
	RunID        string `json:"run_id,omitempty"`
	LastSequence uint64 `json:"last_sequence"`
	Message      string `json:"message,omitempty"`
}

type subscribedLine struct {
	Event       string `json:"event"`
	ID          int64  `json:"id"`
	SessionID   string `json:"session_id,omitempty"`
	RunID       string `json:"run_id,omitempty"`
	JoinedAfter uint64 `json:"joined_after"`
	Message     string `json:"message,omitempty"`
}

type gapLine struct {
	Event           string `json:"event"`
	ID              int64  `json:"id"`
	SessionID       string `json:"session_id,omitempty"`
	RequestedAfter  uint64 `json:"requested_after"`
	OldestAvailable uint64 `json:"oldest_available"`
	LatestAvailable uint64 `json:"latest_available"`
	Message         string `json:"message,omitempty"`
}

type sessionClosedLine struct {
	Event     string `json:"event"`
	ID        int64  `json:"id"`
	SessionID string `json:"session_id,omitempty"`
	Message   string `json:"message,omitempty"`
}

type streamFailedLine struct {
	Event     string `json:"event"`
	ID        int64  `json:"id"`
	SessionID string `json:"session_id,omitempty"`
	RunID     string `json:"run_id,omitempty"`
	Sequence  uint64 `json:"sequence"`
	Message   string `json:"message,omitempty"`
}

type frameLimitLine struct {
	Event     string `json:"event"`
	ID        int64  `json:"id"`
	SessionID string `json:"session_id,omitempty"`
	RunID     string `json:"run_id,omitempty"`
	Sequence  uint64 `json:"sequence"`
	Message   string `json:"message,omitempty"`
}

type responseLine struct {
	ID     int64           `json:"id"`
	OK     bool            `json:"ok"`
	Result json.RawMessage `json:"result"`
	Error  *wireError      `json:"error,omitempty"`
}

type wireError struct {
	Code    string         `json:"code"`
	Message string         `json:"message"`
	Details map[string]any `json:"details,omitempty"`
}

func (s *Server) serveRequest(ctx context.Context, run *runState, request requestLine, lines chan<- outLine) {
	if admitsWork(request.Op) {
		st := s.stopState()
		st.admission.RLock()
		defer st.admission.RUnlock()
		if st.accepted() {
			s.respond(ctx, lines, request, nil, &wireError{Code: "shutting_down", Message: "the endpoint is shutting down and admits no new work"})
			return
		}
	}
	switch request.Op {
	case opEvents:
		s.serveEvents(ctx, run, request, lines)
		return
	case opUnsubscribe:
		s.serveUnsubscribe(ctx, run, request, lines)
		return
	case opOpen:
		if werr := request.only(paramAdapter, paramRequest, paramDirectory); werr != nil {
			s.respond(ctx, lines, request, nil, werr)
			return
		}
		if request.Adapter == "" {
			s.respond(ctx, lines, request, nil, &wireError{Code: "invalid_request", Message: "adapter is required"})
			return
		}
		s.hub.Published(publishedSession(s.serveOpen(ctx, run, request, lines), request), submittedEnvelopeID(request))
		return
	}
	result, werr := s.dispatch(ctx, request)
	s.respond(ctx, lines, request, result, werr)
	if request.Op == opSubmit {
		s.hub.Published(protocol.SessionID(request.SessionID), submittedEnvelopeID(request))
	}
}

func publishedSession(opened protocol.SessionID, request requestLine) protocol.SessionID {
	if opened != "" {
		return opened
	}
	var envelope protocol.Envelope
	if err := json.Unmarshal(request.Request, &envelope); err != nil {
		return ""
	}
	var payload protocol.SessionOpenRequest
	if err := envelope.DecodePayload(&payload); err != nil {
		return ""
	}
	return payload.SessionID
}

func submittedEnvelopeID(request requestLine) protocol.EnvelopeID {
	var envelope struct {
		ID protocol.EnvelopeID `json:"id"`
	}
	if err := json.Unmarshal(request.Request, &envelope); err != nil {
		return ""
	}
	return envelope.ID
}

func (s *Server) respond(ctx context.Context, lines chan<- outLine, request requestLine, result json.RawMessage, werr *wireError) bool {
	response := responseLine{ID: *request.ID, OK: werr == nil, Result: result}
	if werr != nil {
		response.Result = json.RawMessage("null")
		response.Error = werr
	}
	if err := s.send(ctx, lines, response); err != nil {
		s.logger.Printf("servestdio: response %d: %v", *request.ID, err)

		if !errors.Is(err, ErrLineTooLarge) {
			return false
		}

		if werr != nil {
			reduced := responseLine{ID: *request.ID, OK: false, Result: json.RawMessage("null"), Error: &wireError{
				Code: werr.Code, Message: trimMessage(werr.Message),
			}}
			if reducedErr := s.send(ctx, lines, reduced); reducedErr == nil {
				return false
			} else if !errors.Is(reducedErr, ErrLineTooLarge) {
				s.logger.Printf("servestdio: response %d: %v", *request.ID, reducedErr)
				return false
			}
		}
		fallback := responseLine{ID: *request.ID, OK: false, Result: json.RawMessage("null"), Error: &wireError{
			Code: "response_too_large", Message: "the encoded response exceeds the frame limit",
		}}
		if fallbackErr := s.send(ctx, lines, fallback); fallbackErr != nil {
			s.logger.Printf("servestdio: response %d: %v", *request.ID, fallbackErr)
		}
		return false
	}
	return true
}

func (s *Server) dispatch(ctx context.Context, request requestLine) (json.RawMessage, *wireError) {
	switch request.Op {
	case opShutdown:
		if werr := request.only(paramRequest); werr != nil {
			return nil, werr
		}
		return s.shutdownOp(ctx, request)
	case opAdapters:
		if werr := request.only(); werr != nil {
			return nil, werr
		}
		return s.adaptersOp(ctx)
	case opCapabilities:
		if werr := request.only(paramAdapter); werr != nil {
			return nil, werr
		}
		if request.Adapter == "" {
			return nil, &wireError{Code: "invalid_request", Message: "adapter is required"}
		}
		return s.capabilitiesOp(ctx, request.Adapter)
	case opSessions:
		if werr := request.only(); werr != nil {
			return nil, werr
		}
		return s.sessionsOp(ctx)
	case opHistory:
		if werr := request.only(paramCursor, paramLimit); werr != nil {
			return nil, werr
		}
		return s.historyOp(ctx, request)
	case opState:
		if werr := request.only(paramSession); werr != nil {
			return nil, werr
		}
		return s.stateOp(ctx, request.SessionID)
	case opSkills:
		if werr := request.only(paramSession, paramAllowDegraded); werr != nil {
			return nil, werr
		}
		return s.skillsOp(ctx, request)
	case opTools:
		if werr := request.only(paramSession, paramAllowDegraded); werr != nil {
			return nil, werr
		}
		return s.toolsOp(ctx, request)
	case opModels:

		if werr := request.only(paramSession, paramAllowDegraded); werr != nil {
			return nil, werr
		}
		return s.modelsOp(ctx, request)
	case opSubmit, opResolve, opCancel, opTaskOutput, opSettings, opModelSwitch:
		if werr := request.only(paramSession, paramRequest); werr != nil {
			return nil, werr
		}
		switch request.Op {
		case opSubmit:
			return s.submitOp(ctx, request)
		case opResolve:
			return s.resolveOp(ctx, request)
		case opSettings:
			return s.settingsOp(ctx, request)
		case opModelSwitch:
			return s.modelSwitchOp(ctx, request)
		case opTaskOutput:
			return s.taskOutputOp(ctx, request)
		default:
			return s.cancelOp(ctx, request)
		}
	case opClose:
		if werr := request.only(paramSession); werr != nil {
			return nil, werr
		}
		return s.closeOp(ctx, request.SessionID)
	case opWorkList, opWorkStatus, opWorkStart, opWorkSend, opWorkStop, opWorkRead, opWorkCapabilities, opTranscript:
		return s.workOp(ctx, request)
	default:
		return nil, &wireError{Code: "unknown_op", Message: fmt.Sprintf("no op %q", trimMessage(request.Op))}
	}
}

const (
	paramAdapter   = "adapter"
	paramSession   = "session_id"
	paramRequest   = "request"
	paramDirectory = "directory"
	paramAfter     = "after"
	paramRun       = "run_id"
	paramCursor    = "cursor"
	paramLimit     = "limit"

	paramSubscription = "subscription"

	paramAllowDegraded = "allow_degraded_features"
)

func (request requestLine) only(fields ...string) *wireError {
	allowed := make(map[string]bool, len(fields))
	for _, field := range fields {
		allowed[field] = true
	}
	var extra []string
	for _, param := range []string{paramAdapter, paramSession, paramRun, paramAfter, paramRequest, paramCursor, paramLimit, paramAllowDegraded, paramSubscription, paramDirectory} {
		if !allowed[param] && request.present[param] {
			extra = append(extra, param)
		}
	}
	if len(extra) == 0 {
		return nil
	}
	return &wireError{Code: "invalid_request", Message: fmt.Sprintf("op %q accepts no %s parameter", trimMessage(request.Op), strings.Join(extra, ", "))}
}

type adapterInfo struct {
	Name               string                         `json:"name"`
	CapabilityRevision string                         `json:"capability_revision,omitempty"`
	Capabilities       *protocol.CapabilityDescriptor `json:"capabilities,omitempty"`
	Error              string                         `json:"error,omitempty"`
}

func (s *Server) adaptersOp(ctx context.Context) (json.RawMessage, *wireError) {
	statuses := s.hub.Adapters(ctx)
	infos := make([]adapterInfo, 0, len(statuses))
	for _, status := range statuses {
		info := adapterInfo{Name: status.Name}
		if status.Err != nil {
			info.Error = trimMessage(status.Err.Error())
		} else {
			info.CapabilityRevision = status.Descriptor.CapabilityRevision
			info.Capabilities = &status.Descriptor.Capabilities
		}
		infos = append(infos, info)
	}
	return marshalResult(map[string]any{"adapters": infos})
}

func (s *Server) capabilitiesOp(ctx context.Context, name string) (json.RawMessage, *wireError) {

	correlation := protocol.EnvelopeID(s.nextID("request"))
	descriptor, err := s.hub.Probe(ctx, name)
	if err != nil {
		if errors.Is(err, serve.ErrUnknownAdapter) {
			return nil, &wireError{Code: "unknown_adapter", Message: trimMessage(err.Error())}
		}
		return nil, &wireError{Code: "probe_failed", Message: trimMessage(err.Error())}
	}
	response, err := protocol.NewEnvelope(protocol.TypeCapabilitiesResponse, protocol.EnvelopeID(s.nextID("response")), descriptor.Capabilities)
	if err != nil {
		return nil, internalError(err)
	}
	response.InReplyTo = correlation
	response.CapabilityRevision = descriptor.CapabilityRevision
	return envelopeResult(response)
}

type sessionInfo struct {
	SessionID   string               `json:"session_id"`
	Adapter     string               `json:"adapter"`
	Status      string               `json:"status"`
	ActiveRunID string               `json:"active_run_id,omitempty"`
	ActiveRuns  []protocol.ActiveRun `json:"active_runs,omitempty"`
	CreatedAt   string               `json:"created_at"`
}

func (s *Server) sessionsOp(ctx context.Context) (json.RawMessage, *wireError) {
	statuses := s.hub.Sessions(ctx)
	infos := make([]sessionInfo, 0, len(statuses))
	for _, status := range statuses {
		infos = append(infos, sessionInfo{
			SessionID: string(status.SessionID), Adapter: status.Adapter,
			Status: string(status.Status), ActiveRunID: string(status.ActiveRunID),
			ActiveRuns: status.ActiveRuns,
			CreatedAt:  status.CreatedAt.UTC().Format(time.RFC3339),
		})
	}
	return marshalResult(map[string]any{"sessions": infos})
}

func (s *Server) historyOp(ctx context.Context, request requestLine) (json.RawMessage, *wireError) {
	limit := 0
	if request.Limit != nil {
		if *request.Limit < 1 || *request.Limit > binding.MaxLimit {
			return nil, &wireError{Code: "invalid_request", Message: binding.ErrInvalidLimit.Error()}
		}
		limit = *request.Limit
	}
	page, err := s.hub.SessionHistory(ctx, request.Cursor, limit)
	switch {
	case err == nil:
		return marshalResult(page)
	case errors.Is(err, serve.ErrNoSessionHistory):
		return nil, &wireError{Code: "unsupported_feature", Message: err.Error(), Details: map[string]any{
			"feature": protocol.FeatureSessionList, "reason": base.ControlUnadvertised,
		}}
	case errors.Is(err, binding.ErrInvalidCursor):
		return nil, &wireError{Code: "invalid_cursor", Message: err.Error()}
	case errors.Is(err, binding.ErrInvalidLimit):
		return nil, &wireError{Code: "invalid_request", Message: err.Error()}
	default:
		return nil, &wireError{Code: "history_failed", Message: "the session history could not be read"}
	}
}

func (s *Server) openOp(ctx context.Context, request requestLine, stream context.Context) (json.RawMessage, *serve.Subscription, *wireError) {
	envelope, werr := s.gateRequest(request.Request, protocol.TypeSessionOpenRequest)
	if werr != nil {
		return nil, nil, werr
	}
	var payload protocol.SessionOpenRequest
	if err := envelope.DecodePayload(&payload); err != nil {
		return nil, nil, &wireError{Code: "invalid_payload", Message: trimMessage(err.Error())}
	}
	if _, found := s.hub.Registry().Lookup(request.Adapter); !found {
		return nil, nil, &wireError{Code: "unknown_adapter", Message: fmt.Sprintf("no adapter %q", trimMessage(request.Adapter))}
	}
	directory := ""
	if request.Directory != nil {
		directory = *request.Directory
		if !s.hub.Registry().ServesAnyDirectory(request.Adapter) {
			return nil, nil, &wireError{Code: "invalid_request", Message: "directory requires an any_directory adapter"}
		}
		if !filepath.IsAbs(directory) {
			return nil, nil, &wireError{Code: "invalid_request", Message: "directory must be an absolute path"}
		}
		info, err := os.Stat(directory)
		if err != nil || !info.IsDir() {
			return nil, nil, &wireError{Code: "invalid_request", Message: "directory must name an existing directory"}
		}
	}
	revision, refusal := serve.AttachmentGate(ctx, s.hub, request.Adapter, envelope.CapabilityRevision, payload)
	if refusal == nil {
		var electionRevision string
		electionRevision, refusal = serve.ElectionGate(ctx, s.hub, request.Adapter, envelope.CapabilityRevision, payload)
		if electionRevision != "" {
			revision = electionRevision
		}
	}
	if refusal != nil {
		var stale *serve.StaleRevisionError
		if errors.As(refusal, &stale) {
			return nil, nil, &wireError{Code: "stale_capabilities", Message: stale.Error(), Details: map[string]any{
				"expected_revision": stale.Expected, "current_revision": stale.Current,
			}}
		}
		code, message, details, typed := serve.ControlRefusal(refusal)
		if !typed {

			return nil, nil, &wireError{Code: "probe_failed", Message: adapterMessage(refusal)}
		}
		return nil, nil, &wireError{Code: code, Message: trimMessage(message), Details: details}
	}
	attachments, unresolvable := serve.ResolveAttachments(s.hub, payload.ToolSources)
	if unresolvable != nil {

		return nil, nil, &wireError{Code: "unsupported_feature", Message: trimMessage(unresolvable.Error()), Details: map[string]any{
			"feature": protocol.FeatureToolSourcesAttach, "reason": base.ControlUnsatisfiable, "source": unresolvable.Source,
		}}
	}
	open := base.OpenRequest{
		SessionID:             payload.SessionID,
		Participant:           protocol.Participant{ID: serve.DefaultParticipant},
		AllowDegradedFeatures: payload.AllowDegradedFeatures,
		ToolSources:           attachments,
		Tools:                 payload.Tools,
		Reopen:                payload.Reopen,
		WithdrawHeld:          payload.WithdrawHeld,
		ReasoningLevel:        payload.ReasoningLevel,
		CompactionPolicy:      payload.CompactionPolicy,
		ToolChoice:            payload.ToolChoice,
		SkillChoice:           payload.SkillChoice,
	}
	if payload.Metadata != nil {
		open.Metadata = make(map[string]any, len(payload.Metadata))
		for key, raw := range payload.Metadata {
			var value any
			if err := json.Unmarshal(raw, &value); err != nil {
				return nil, nil, &wireError{Code: "invalid_payload", Message: fmt.Sprintf("metadata %q: %v", trimMessage(key), trimMessage(err.Error()))}
			}
			open.Metadata[key] = value
		}
	}
	opened, err := serve.OpenCompound(ctx, s.hub, request.Adapter, open, serve.CompoundOpen{
		Directory: directory,
		Subscribe: payload.Subscribe,
		Stream:    stream,
		Message:   payload.Message,
		RequestID: envelope.ID,
	})
	entry, state := opened.Session, opened.State
	if err != nil {

		if code, message, details, ok := serve.ControlRefusal(err); ok {
			return nil, nil, &wireError{Code: code, Message: trimMessage(message), Details: details}
		}
		code := "open_failed"
		switch {
		case errors.Is(err, serve.ErrUnknownAdapter):
			code = "unknown_adapter"
		case errors.Is(err, serve.ErrSessionExists):
			code = "session_exists"
		case errors.Is(err, serve.ErrUnknownSession):
			code = "unknown_session"
		case errors.Is(err, base.ErrSessionClosed):
			code = "session_closed"
		}
		return nil, nil, &wireError{Code: code, Message: adapterMessage(err)}
	}
	handedOff := false
	defer func() {
		if !handedOff && opened.Subscription != nil {
			opened.Subscription.Close()
		}
	}()

	response, err := protocol.NewEnvelope(protocol.TypeSessionOpenResponse, protocol.EnvelopeID(s.nextID("response")), state)
	if err != nil {

		s.logger.Printf("servestdio: open %d: encode response: %v", *request.ID, err)
		return nil, nil, s.refuseUnencodableOpen(ctx, request, entry, payload.SessionID != "" && payload.Message == nil, admittedRun(opened))
	}
	response.InReplyTo = envelope.ID
	response.SessionID = state.SessionID

	response.CapabilityRevision = envelope.CapabilityRevision
	if revision != "" {
		response.CapabilityRevision = revision
	}
	result, werr := envelopeResult(response)
	if werr != nil {
		return nil, nil, werr
	}
	if !s.fits(responseLine{ID: *request.ID, OK: true, Result: result}) {
		return nil, nil, s.refuseOversizedOpen(ctx, request, entry, payload.SessionID != "" && payload.Message == nil, admittedRun(opened))
	}
	handedOff = true
	return result, opened.Subscription, nil
}

func admittedRun(opened serve.CompoundResult) protocol.RunID {
	if opened.Admission == nil || opened.Admission.Admission == protocol.AdmissionSteered {
		return ""
	}
	return opened.Admission.RunID
}

func (s *Server) refuseUnencodableOpen(ctx context.Context, request requestLine, entry *serve.Session, named bool, admitted protocol.RunID) *wireError {
	if named {
		return &wireError{Code: "internal", Message: "the open response could not be encoded; the session is open under the session_id the request supplied"}
	}
	rollback, cancelRollback := context.WithTimeout(context.WithoutCancel(ctx), s.shutdown)
	if admitted != "" {
		_, _ = s.rollbackRun(rollback, entry, admitted)
	}
	err := serve.Rollback(rollback, s.hub, entry)
	cancelRollback()
	if err == nil || errors.Is(err, base.ErrSessionClosed) {
		return &wireError{Code: "internal", Message: "the open response could not be encoded; the session was rolled back"}
	}
	s.logger.Printf("servestdio: roll back open %d: %v", *request.ID, err)
	return &wireError{Code: "internal", Message: "the open response could not be encoded; rolling the session back failed and it may still be live"}
}

func (s *Server) refuseOversizedOpen(ctx context.Context, request requestLine, entry *serve.Session, named bool, admitted protocol.RunID) *wireError {
	if named {
		return &wireError{Code: "response_too_large", Message: "the open response exceeds the frame limit; the session is open under the session_id the request supplied"}
	}
	rollback, cancelRollback := context.WithTimeout(context.WithoutCancel(ctx), s.shutdown)
	if admitted != "" {
		_, _ = s.rollbackRun(rollback, entry, admitted)
	}
	err := serve.Rollback(rollback, s.hub, entry)
	cancelRollback()
	if err == nil || errors.Is(err, base.ErrSessionClosed) {
		return &wireError{Code: "response_too_large", Message: "the open response exceeds the frame limit; the session was rolled back"}
	}
	s.logger.Printf("servestdio: roll back open %d: %v", *request.ID, err)
	return &wireError{Code: "response_too_large", Message: "the open response exceeds the frame limit; rolling the session back failed and it may still be live"}
}

func (s *Server) submitOp(ctx context.Context, request requestLine) (json.RawMessage, *wireError) {
	envelope, werr := s.gateRequest(request.Request, protocol.TypeSessionMessageSubmitRequest, protocol.TypeSessionCompactRequest)
	if werr != nil {
		return nil, werr
	}
	admit, err := serve.Admission(envelope)
	if err != nil {
		return nil, &wireError{Code: "invalid_payload", Message: trimMessage(err.Error())}
	}
	entry, werr := s.lookupSession(request.SessionID)
	if werr != nil {
		return nil, werr
	}
	admission, err := admit(ctx, entry)
	if err != nil {
		return nil, submitError(err)
	}
	response, err := protocol.NewEnvelope(admission.Type, protocol.EnvelopeID(s.nextID("response")), admission.Payload)
	if err != nil {
		return nil, internalError(err)
	}
	response.InReplyTo = envelope.ID
	response.SessionID = admission.SessionID
	response.RunID = admission.RunID
	response.CapabilityRevision = envelope.CapabilityRevision
	result, werr := envelopeResult(response)
	if werr != nil {
		return nil, werr
	}
	if !s.fits(responseLine{ID: *request.ID, OK: true, Result: result}) {
		if submitted, ok := admission.Payload.(protocol.MessageSubmitResponse); ok && submitted.Admission == protocol.AdmissionSteered {
			return nil, &wireError{Code: "response_too_large", Message: "the submit acknowledgement exceeds the frame limit; the steered run was left running"}
		}
		rollback, cancelRollback := context.WithTimeout(context.WithoutCancel(ctx), s.shutdown)
		outcome, err := s.rollbackRun(rollback, entry, admission.RunID)
		cancelRollback()
		if err != nil {
			s.logger.Printf("servestdio: roll back submit %d: %v", *request.ID, err)
			var terminal *base.RunTerminalError
			message := "the submit acknowledgement exceeds the frame limit; rolling the run back failed and the run may still be live"
			if errors.As(err, &terminal) || errors.Is(err, base.ErrRunNotFound) || errors.Is(err, base.ErrSessionClosed) {
				message = "the submit acknowledgement exceeds the frame limit; the run settled before the rollback"
			}
			return nil, &wireError{Code: "response_too_large", Message: message}
		}
		switch outcome {
		case protocol.TypeRunCancelled:
			return nil, &wireError{Code: "response_too_large", Message: "the submit acknowledgement exceeds the frame limit; the run was cancelled"}
		case "":
			return nil, &wireError{Code: "response_too_large", Message: "the submit acknowledgement exceeds the frame limit; the run's cancellation did not settle within the rollback window and may still be live"}
		default:

			return nil, &wireError{Code: "response_too_large", Message: "the submit acknowledgement exceeds the frame limit; the run settled before the rollback (" + string(outcome) + ")"}
		}
	}
	return result, nil
}

func (s *Server) rollbackRun(ctx context.Context, entry *serve.Session, runID protocol.RunID) (protocol.EnvelopeType, error) {
	subscription, err := s.hub.Subscribe(ctx, entry.ID())
	if err != nil {
		return "", err
	}
	defer subscription.Close()
	if _, err = entry.Cancel(ctx, runID); err != nil {
		return "", err
	}
	for {
		envelope, nextErr := subscription.Next()
		if nextErr != nil {
			return "", nil
		}
		if envelope.RunID != runID {
			continue
		}
		switch envelope.Type {
		case protocol.TypeRunCancelled, protocol.TypeRunCompleted, protocol.TypeRunFailed:
			return envelope.Type, nil
		}
	}
}

func (s *Server) fits(value any) bool {
	line, err := json.Marshal(value)
	return err == nil && len(line) <= s.frameLimit
}

func submitError(err error) *wireError {

	if code, message, details, ok := serve.ControlRefusal(err); ok {
		return &wireError{Code: code, Message: trimMessage(message), Details: details}
	}
	code := "internal"
	switch {
	case errors.Is(err, serve.ErrScopeMismatch):
		code = "scope_mismatch"
	case errors.Is(err, base.ErrSessionClosed):
		code = "session_closed"
	case errors.Is(err, base.ErrRunActive):
		code = "run_active"
	case errors.Is(err, base.ErrInvalidSubmission), errors.Is(err, base.ErrUnsupportedInput):
		code = "invalid_submission"
	case errors.Is(err, context.Canceled), errors.Is(err, context.DeadlineExceeded):
		code = "request_cancelled"
	}
	return &wireError{Code: code, Message: adapterMessage(err)}
}

func (s *Server) resolveOp(ctx context.Context, request requestLine) (json.RawMessage, *wireError) {
	envelope, werr := s.gateRequest(request.Request, protocol.TypeActionPermissionResolveRequest, protocol.TypeUserInputResolveRequest, protocol.TypeActionCallResolveRequest)
	if werr != nil {
		return nil, werr
	}
	entry, werr := s.lookupSession(request.SessionID)
	if werr != nil {
		return nil, werr
	}
	if envelope.Type == protocol.TypeActionCallResolveRequest {
		return s.resolveCallOp(ctx, entry, envelope)
	}
	resolution := base.InteractionResolution{}
	switch envelope.Type {
	case protocol.TypeActionPermissionResolveRequest:
		var payload protocol.PermissionResolveRequest
		if err := envelope.DecodePayload(&payload); err != nil {
			return nil, &wireError{Code: "invalid_payload", Message: trimMessage(err.Error())}
		}
		resolution = base.InteractionResolution{RunID: payload.RunID, RespondedBy: payload.RespondedBy, Permission: &payload}
	case protocol.TypeUserInputResolveRequest:
		var payload protocol.UserInputResolveRequest
		if err := envelope.DecodePayload(&payload); err != nil {
			return nil, &wireError{Code: "invalid_payload", Message: trimMessage(err.Error())}
		}
		resolution = base.InteractionResolution{RunID: payload.RunID, RespondedBy: payload.RespondedBy, Input: &payload}
	}
	if err := entry.Resolve(ctx, resolution); err != nil {
		code := "internal"
		switch {
		case errors.Is(err, serve.ErrScopeMismatch):
			code = "scope_mismatch"
		case errors.Is(err, base.ErrSessionClosed):
			code = "session_closed"
		case errors.Is(err, base.ErrRunNotFound):
			code = "run_not_found"
		case errors.Is(err, base.ErrInteractionNotFound), errors.Is(err, base.ErrInteractionResolved), errors.Is(err, base.ErrWrongResponder), errors.Is(err, base.ErrInvalidResolution):
			code = "resolution_rejected"
		case errors.Is(err, context.Canceled), errors.Is(err, context.DeadlineExceeded):
			code = "request_cancelled"
		}
		return nil, &wireError{Code: code, Message: adapterMessage(err)}
	}
	var response protocol.Envelope
	var err error
	if envelope.Type == protocol.TypeActionPermissionResolveRequest {
		var payload protocol.PermissionResolveRequest
		_ = envelope.DecodePayload(&payload)
		response, err = protocol.NewEnvelope(protocol.TypeActionPermissionResolveResponse, protocol.EnvelopeID(s.nextID("response")), protocol.PermissionResolveResponse{
			InteractionID: payload.InteractionID, SessionID: payload.SessionID, RunID: payload.RunID, Accepted: true,
		})
	} else {
		var payload protocol.UserInputResolveRequest
		_ = envelope.DecodePayload(&payload)
		response, err = protocol.NewEnvelope(protocol.TypeUserInputResolveResponse, protocol.EnvelopeID(s.nextID("response")), protocol.UserInputResolveResponse{
			InteractionID: payload.InteractionID, SessionID: payload.SessionID, RunID: payload.RunID, Accepted: true,
		})
	}
	if err != nil {
		return nil, internalError(err)
	}
	response.InReplyTo = envelope.ID
	response.SessionID = entry.ID()
	response.RunID = resolution.RunID
	response.CapabilityRevision = envelope.CapabilityRevision
	return envelopeResult(response)
}

func (s *Server) resolveCallOp(ctx context.Context, entry *serve.Session, envelope protocol.Envelope) (json.RawMessage, *wireError) {
	var payload protocol.ActionCallResolveRequest
	if err := envelope.DecodePayload(&payload); err != nil {
		return nil, &wireError{Code: "invalid_payload", Message: trimMessage(err.Error())}
	}
	answer, err := entry.ResolveCall(ctx, base.CallResolution{RequestID: envelope.ID, Request: payload})
	if err != nil {

		if code, message, details, typed := serve.ControlRefusal(err); typed {
			return nil, &wireError{Code: code, Message: trimMessage(message), Details: details}
		}
		code := "internal"
		switch {
		case errors.Is(err, serve.ErrScopeMismatch):
			code = "scope_mismatch"
		case errors.Is(err, base.ErrUnsupportedInput):
			code = "unsupported_feature"
		case errors.Is(err, base.ErrSessionClosed):
			code = "session_closed"
		case errors.Is(err, context.Canceled), errors.Is(err, context.DeadlineExceeded):
			code = "request_cancelled"
		}
		return nil, &wireError{Code: code, Message: adapterMessage(err)}
	}
	response, err := protocol.NewEnvelope(protocol.TypeActionCallResolveResponse, protocol.EnvelopeID(s.nextID("response")), answer)
	if err != nil {
		return nil, internalError(err)
	}
	response.InReplyTo = envelope.ID
	response.SessionID = entry.ID()
	response.RunID = payload.RunID
	response.CapabilityRevision = envelope.CapabilityRevision
	return envelopeResult(response)
}

func (s *Server) cancelOp(ctx context.Context, request requestLine) (json.RawMessage, *wireError) {
	envelope, werr := s.gateRequest(request.Request, protocol.TypeRunCancelRequest, protocol.TypeSessionTaskCancelRequest)
	if werr != nil {
		return nil, werr
	}
	if envelope.Type == protocol.TypeSessionTaskCancelRequest {
		return s.cancelTaskOp(ctx, request, envelope)
	}
	var payload protocol.RunCancelRequest
	if err := envelope.DecodePayload(&payload); err != nil {
		return nil, &wireError{Code: "invalid_payload", Message: trimMessage(err.Error())}
	}
	entry, werr := s.lookupSession(request.SessionID)
	if werr != nil {
		return nil, werr
	}
	if payload.SessionID != entry.ID() {
		message := trimMessage(fmt.Sprintf("payload session_id %q does not match the addressed session %q", payload.SessionID, entry.ID()))
		return nil, &wireError{Code: "scope_mismatch", Message: message}
	}
	ack, err := entry.Cancel(ctx, payload.RunID)
	if err != nil {
		code := "internal"
		var terminal *base.RunTerminalError
		switch {
		case errors.As(err, &terminal):
			code = "run_terminal"
		case errors.Is(err, base.ErrRunNotFound):
			code = "run_not_found"
		case errors.Is(err, base.ErrSessionClosed):
			code = "session_closed"
		case errors.Is(err, context.Canceled), errors.Is(err, context.DeadlineExceeded):
			code = "request_cancelled"
		}
		return nil, &wireError{Code: code, Message: adapterMessage(err)}
	}
	response, err := protocol.NewEnvelope(protocol.TypeRunCancelResponse, protocol.EnvelopeID(s.nextID("response")), ack)
	if err != nil {
		return nil, internalError(err)
	}
	response.InReplyTo = envelope.ID
	response.SessionID = ack.SessionID
	response.RunID = ack.RunID
	response.CapabilityRevision = envelope.CapabilityRevision
	return envelopeResult(response)
}

func (s *Server) taskOutputOp(ctx context.Context, request requestLine) (json.RawMessage, *wireError) {
	envelope, werr := s.gateRequest(request.Request, protocol.TypeSessionTaskOutputRequest)
	if werr != nil {
		return nil, werr
	}
	var payload protocol.SessionTaskOutputRequest
	if err := envelope.DecodePayload(&payload); err != nil {
		return nil, &wireError{Code: "invalid_payload", Message: trimMessage(err.Error())}
	}
	entry, werr := s.lookupSession(request.SessionID)
	if werr != nil {
		return nil, werr
	}
	if payload.SessionID != entry.ID() || (envelope.SessionID != "" && envelope.SessionID != entry.ID()) {
		return nil, &wireError{Code: "scope_mismatch", Message: "request session does not match the addressed session"}
	}
	result, err := entry.TaskOutput(ctx, payload.TaskID, payload.From)
	if err != nil {
		code := "internal"
		switch {
		case errors.Is(err, base.ErrInvalidRequest):
			code = "invalid_request"
		case errors.Is(err, base.ErrInvalidSubmission):
			code = "invalid_submission"
		case errors.Is(err, base.ErrUnsupportedInput):
			code = "unsupported_feature"
		case errors.Is(err, base.ErrSessionClosed):
			code = "session_closed"
		case errors.Is(err, context.Canceled), errors.Is(err, context.DeadlineExceeded):
			code = "request_cancelled"
		}
		return nil, &wireError{Code: code, Message: adapterMessage(err)}
	}
	response, err := protocol.NewEnvelope(protocol.TypeSessionTaskOutputResponse, protocol.EnvelopeID(s.nextID("response")), result)
	if err != nil {
		return nil, internalError(err)
	}
	response.InReplyTo, response.SessionID, response.CapabilityRevision = envelope.ID, entry.ID(), envelope.CapabilityRevision
	return envelopeResult(response)
}

func (s *Server) cancelTaskOp(ctx context.Context, request requestLine, envelope protocol.Envelope) (json.RawMessage, *wireError) {
	var payload protocol.SessionTaskCancelRequest
	if err := envelope.DecodePayload(&payload); err != nil {
		return nil, &wireError{Code: "invalid_payload", Message: trimMessage(err.Error())}
	}
	entry, werr := s.lookupSession(request.SessionID)
	if werr != nil {
		return nil, werr
	}
	if payload.SessionID != entry.ID() || (envelope.SessionID != "" && envelope.SessionID != entry.ID()) {
		return nil, &wireError{Code: "scope_mismatch", Message: "request session does not match the addressed session"}
	}
	ack, err := entry.CancelTask(ctx, payload.TaskID)
	if err != nil {
		code := "internal"
		switch {
		case errors.Is(err, base.ErrUnsupportedInput):
			code = "unsupported_feature"
		case errors.Is(err, base.ErrInvalidSubmission):
			code = "invalid_submission"
		case errors.Is(err, base.ErrSessionClosed):
			code = "session_closed"
		case errors.Is(err, context.Canceled), errors.Is(err, context.DeadlineExceeded):
			code = "request_cancelled"
		}
		return nil, &wireError{Code: code, Message: adapterMessage(err)}
	}
	response, err := protocol.NewEnvelope(protocol.TypeSessionTaskCancelResponse, protocol.EnvelopeID(s.nextID("response")), ack)
	if err != nil {
		return nil, internalError(err)
	}
	response.InReplyTo, response.SessionID, response.CapabilityRevision = envelope.ID, entry.ID(), envelope.CapabilityRevision
	return envelopeResult(response)
}

func (s *Server) settingsOp(ctx context.Context, request requestLine) (json.RawMessage, *wireError) {
	envelope, werr := s.gateRequest(request.Request, protocol.TypeSessionSettingsUpdateRequest)
	if werr != nil {
		return nil, werr
	}
	var payload protocol.SessionSettingsUpdateRequest
	if err := envelope.DecodePayload(&payload); err != nil {
		return nil, &wireError{Code: "invalid_payload", Message: trimMessage(err.Error())}
	}
	entry, werr := s.lookupSession(request.SessionID)
	if werr != nil {
		return nil, werr
	}
	updated, _, err := entry.UpdateSettings(ctx, payload)
	if err != nil {
		return nil, submitError(err)
	}
	response, err := protocol.NewEnvelope(protocol.TypeSessionSettingsUpdateResponse, protocol.EnvelopeID(s.nextID("response")), updated)
	if err != nil {
		return nil, internalError(err)
	}
	response.InReplyTo = envelope.ID
	response.SessionID = updated.SessionID
	response.CapabilityRevision = envelope.CapabilityRevision
	return envelopeResult(response)
}

func (s *Server) modelSwitchOp(ctx context.Context, request requestLine) (json.RawMessage, *wireError) {
	envelope, werr := s.gateRequest(request.Request, protocol.TypeSessionModelSwitchRequest)
	if werr != nil {
		return nil, werr
	}
	var payload protocol.SessionModelSwitchRequest
	if err := envelope.DecodePayload(&payload); err != nil {
		return nil, &wireError{Code: "invalid_payload", Message: trimMessage(err.Error())}
	}
	id := protocol.SessionID(request.SessionID)
	if payload.SessionID != id || envelope.SessionID != id {
		return nil, &wireError{Code: "scope_mismatch", Message: "session_id does not match the addressed session"}
	}
	entry, werr := s.lookupSession(request.SessionID)
	if werr != nil {
		return nil, werr
	}
	switched, _, err := entry.SwitchModel(ctx, payload)
	if err != nil {
		return nil, submitError(err)
	}
	response, err := protocol.NewEnvelope(protocol.TypeSessionModelSwitchResponse, protocol.EnvelopeID(s.nextID("response")), switched)
	if err != nil {
		return nil, internalError(err)
	}
	response.InReplyTo, response.SessionID, response.CapabilityRevision = envelope.ID, switched.SessionID, envelope.CapabilityRevision
	return envelopeResult(response)
}

func (s *Server) stateOp(ctx context.Context, sessionID string) (json.RawMessage, *wireError) {
	entry, werr := s.lookupSession(sessionID)
	if werr != nil {
		return nil, werr
	}
	state, err := entry.State(ctx)
	if err != nil && !errors.Is(err, base.ErrSessionClosed) {
		return nil, &wireError{Code: "state_failed", Message: adapterMessage(err)}
	}
	response, err := protocol.NewEnvelope(protocol.TypeSessionStateResponse, protocol.EnvelopeID(s.nextID("response")), state)
	if err != nil {
		return nil, internalError(err)
	}
	response.InReplyTo = protocol.EnvelopeID(s.nextID("request"))
	response.SessionID = state.SessionID
	return envelopeResult(response)
}

func (s *Server) skillsOp(ctx context.Context, request requestLine) (json.RawMessage, *wireError) {
	entry, werr := s.lookupSession(request.SessionID)
	if werr != nil {
		return nil, werr
	}
	catalog, err := entry.Skills(ctx, protocol.SkillsListRequest{SessionID: entry.ID(), AllowDegradedFeatures: request.AllowDegradedFeatures})
	if err != nil {
		return nil, catalogError(err, "skills_failed")
	}
	response, err := protocol.NewEnvelope(protocol.TypeSkillsListResponse, protocol.EnvelopeID(s.nextID("response")), catalog.Skills)
	if err != nil {
		return nil, internalError(err)
	}
	response.InReplyTo = protocol.EnvelopeID(s.nextID("request"))
	response.SessionID = entry.ID()
	response.CapabilityRevision = catalog.Revision
	return envelopeResult(response)
}

func (s *Server) toolsOp(ctx context.Context, request requestLine) (json.RawMessage, *wireError) {
	entry, werr := s.lookupSession(request.SessionID)
	if werr != nil {
		return nil, werr
	}
	catalog, err := entry.Tools(ctx, protocol.ToolsListRequest{SessionID: entry.ID(), AllowDegradedFeatures: request.AllowDegradedFeatures})
	if err != nil {
		return nil, toolsError(err)
	}
	response, err := protocol.NewEnvelope(protocol.TypeActionToolsListResponse, protocol.EnvelopeID(s.nextID("response")), catalog.Tools)
	if err != nil {
		return nil, internalError(err)
	}
	response.InReplyTo = protocol.EnvelopeID(s.nextID("request"))

	response.SessionID = entry.ID()
	response.CapabilityRevision = catalog.Revision
	return envelopeResult(response)
}

func toolsError(err error) *wireError {
	if code, message, details, ok := serve.ControlRefusal(err); ok {
		return &wireError{Code: code, Message: message, Details: details}
	}
	switch {
	case errors.Is(err, base.ErrToolCatalogUnavailable):
		return &wireError{Code: "unsupported_feature", Message: adapterMessage(err), Details: map[string]any{
			"feature": protocol.FeatureToolsList, "reason": base.ControlUnadvertised,
		}}
	case errors.Is(err, base.ErrSessionClosed):
		return &wireError{Code: "session_closed", Message: adapterMessage(err)}
	case errors.Is(err, context.Canceled), errors.Is(err, context.DeadlineExceeded):
		return &wireError{Code: "request_cancelled", Message: adapterMessage(err)}
	}
	return &wireError{Code: "tools_failed", Message: adapterMessage(err)}
}

func (s *Server) modelsOp(ctx context.Context, request requestLine) (json.RawMessage, *wireError) {
	entry, werr := s.lookupSession(request.SessionID)
	if werr != nil {
		return nil, werr
	}
	catalog, err := entry.Models(ctx, protocol.ModelsRequest{SessionID: entry.ID(), AllowDegradedFeatures: request.AllowDegradedFeatures})
	if err != nil {
		return nil, catalogError(err, "internal")
	}
	response, err := protocol.NewEnvelope(protocol.TypeModelsResponse, protocol.EnvelopeID(s.nextID("response")), catalog.Models)
	if err != nil {
		return nil, internalError(err)
	}
	response.InReplyTo = protocol.EnvelopeID(s.nextID("request"))

	response.SessionID = entry.ID()

	response.CapabilityRevision = catalog.Revision
	return envelopeResult(response)
}

func catalogError(err error, fallback string) *wireError {
	if code, message, details, ok := serve.ControlRefusal(err); ok {
		return &wireError{Code: code, Message: trimMessage(message), Details: details}
	}
	code := fallback
	switch {
	case errors.Is(err, serve.ErrScopeMismatch):
		code = "scope_mismatch"
	case errors.Is(err, base.ErrSessionClosed):
		code = "session_closed"
	case errors.Is(err, context.Canceled), errors.Is(err, context.DeadlineExceeded):
		code = "request_cancelled"
	}
	return &wireError{Code: code, Message: adapterMessage(err)}
}

func (s *Server) closeOp(ctx context.Context, sessionID string) (json.RawMessage, *wireError) {
	entry, werr := s.lookupSession(sessionID)
	if werr != nil {
		return nil, werr
	}

	if err := entry.Close(ctx); err != nil {
		code := "internal"
		switch {
		case errors.Is(err, base.ErrRunActive):
			code = "run_active"
		case errors.Is(err, base.ErrSessionClosed):
			code = "session_closed"
		case errors.Is(err, context.Canceled), errors.Is(err, context.DeadlineExceeded):
			code = "request_cancelled"
		}
		return nil, &wireError{Code: code, Message: adapterMessage(err)}
	}
	return json.RawMessage("null"), nil
}

func (s *Server) serveUnsubscribe(ctx context.Context, run *runState, request requestLine, lines chan<- outLine) {
	if werr := request.only(paramSubscription); werr != nil {
		s.respond(ctx, lines, request, nil, werr)
		return
	}
	if request.Subscription == nil {
		s.respond(ctx, lines, request, nil, &wireError{Code: "invalid_request", Message: "subscription is the id of the request that started it"})
		return
	}
	run.unsubscribe(ctx, *request.Subscription)
	s.respond(ctx, lines, request, json.RawMessage("null"), nil)
}

func (s *Server) serveEvents(ctx context.Context, run *runState, request requestLine, lines chan<- outLine) {
	id := *request.ID
	fail := func(werr *wireError) { s.respond(ctx, lines, request, nil, werr) }
	if werr := request.only(paramSession, paramRun, paramAfter); werr != nil {
		fail(werr)
		return
	}
	entry, werr := s.lookupSession(request.SessionID)
	if werr != nil {
		fail(werr)
		return
	}

	if entry.IsClosed() {
		fail(&wireError{Code: "session_closed", Message: "the session is closed"})
		return
	}
	var options []serve.SubscribeOption

	var resumeFrom uint64
	if len(request.After) > 0 && string(request.After) != "null" {

		after, err := strconv.ParseUint(string(request.After), 10, 64)
		if err != nil {
			fail(&wireError{Code: "invalid_cursor", Message: fmt.Sprintf("cursor %s is not an unsigned sequence", strconv.Quote(trimMessage(string(request.After))))})
			return
		}
		resumeFrom = after
		options = append(options, serve.After(protocol.RunID(request.RunID), after))
	} else if request.RunID != "" {
		fail(&wireError{Code: "invalid_cursor", Message: "run_id names the run a cursor belongs to; it has no meaning without after"})
		return
	}

	stream, outcome, why := run.attach(id)
	switch outcome {
	case closedToWork:
		fail(&wireError{Code: "request_cancelled", Message: "shutdown began before the subscription started"})
		return
	case refused:

		fail(&wireError{Code: "busy", Message: why + "; a subscription ends when the host unsubscribes it, at an overflow or stream failure, or when its session closes — send this request again once one has"})
		return
	}

	subscription, err := s.hub.Subscribe(stream.ctx, entry.ID(), options...)
	var gap *base.ReplayGap
	if errors.As(err, &gap) {
		run.detach(stream)
		if !s.respond(ctx, lines, request, json.RawMessage("null"), nil) {
			return
		}

		s.endSubscription(ctx, lines, id,
			gapLine{
				Event: signalReplayGap, ID: id, SessionID: string(entry.ID()),
				RequestedAfter: gap.RequestedAfter, OldestAvailable: gap.OldestAvailable, LatestAvailable: gap.LatestAvailable,
				Message: "requested replay cursor is no longer retained; resume with a cursor at or after oldest_available - 1",
			},
			gapLine{
				Event: signalReplayGap, ID: id,
				RequestedAfter: gap.RequestedAfter, OldestAvailable: gap.OldestAvailable, LatestAvailable: gap.LatestAvailable,
			})
		return
	}
	if err != nil {
		run.detach(stream)
		code := "internal"
		switch {

		case errors.Is(err, base.ErrSessionClosed):
			code = "session_closed"
		case errors.Is(err, serve.ErrNoRunToResume):
			code = "no_run_to_resume"
		case errors.Is(err, base.ErrReplayCursorFuture):
			code = "replay_cursor_future"
		case errors.Is(err, base.ErrRunNotFound):
			code = "run_not_found"
		case errors.Is(err, context.Canceled), errors.Is(err, context.DeadlineExceeded):
			code = "request_cancelled"
		}
		fail(&wireError{Code: code, Message: adapterMessage(err)})
		return
	}
	if !s.respond(ctx, lines, request, json.RawMessage("null"), nil) {

		run.detach(stream)
		subscription.Close()
		return
	}
	go func() {
		defer run.detach(stream)
		s.pump(stream.ctx, entry, subscription, id, resumeFrom, lines)
	}()
}

type runCursor struct {
	run      protocol.RunID
	sequence uint64
}

type subscriptionEndingKind uint8

const (
	subscriptionQuiet subscriptionEndingKind = iota
	subscriptionOverflow
	subscriptionClosed
	subscriptionFailed
	subscriptionFrameLimit
)

type subscriptionEnding struct {
	kind    subscriptionEndingKind
	cursor  runCursor
	message string
}

func (s *Server) pump(ctx context.Context, entry *serve.Session, subscription *serve.Subscription, id int64, resumeFrom uint64, lines chan<- outLine) {
	defer subscription.Close()

	if run, joined, mid := subscription.JoinedAt(); mid {
		if err := s.announceJoin(ctx, lines, entry, id, run, joined); err != nil {
			s.logger.Printf("servestdio: subscription %d: %v", id, err)
			return
		}
	}

	ending := s.pumpEvents(ctx, entry, subscription, id, runCursor{sequence: resumeFrom}, lines)
	s.writeSubscriptionEnding(ctx, lines, id, entry.ID(), ending)
}

func (s *Server) pumpEvents(ctx context.Context, entry *serve.Session, subscription *serve.Subscription, id int64, cursor runCursor, lines chan<- outLine) subscriptionEnding {
	for {
		envelope, err := subscription.Next()
		if err != nil {
			var overflow *serve.OverflowError
			switch {
			case errors.As(err, &overflow):
				return subscriptionEnding{kind: subscriptionOverflow, cursor: runCursor{overflow.RunID, overflow.LastSequence}}
			case errors.Is(err, io.EOF):
				if entry.IsClosed() {
					return subscriptionEnding{kind: subscriptionClosed}
				}
				return subscriptionEnding{}
			case ctx.Err() != nil:
				return subscriptionEnding{}
			default:
				s.logger.Printf("servestdio: subscription %d: %v", id, err)
				return streamFailure(cursor)
			}
		}

		data, err := json.Marshal(envelope)
		if err != nil {
			s.logger.Printf("servestdio: subscription %d: encode envelope: %v", id, err)
			return streamFailure(cursor)
		}
		line := envelopeLine{
			Event: signalEnvelope, ID: id, SessionID: string(entry.ID()),
			Sequence: runEventSequence(envelope), Envelope: data,
		}
		err = s.send(ctx, lines, line)
		if errors.Is(err, ErrLineTooLarge) && envelope.Type == protocol.TypeEndpointShutdownStarted {
			err = s.sendShutdownMode(ctx, lines, line, envelope)
			if errors.Is(err, ErrLineTooLarge) {
				continue
			}
		}
		if err != nil {
			s.logger.Printf("servestdio: subscription %d: %v", id, err)
			if errors.Is(err, ErrLineTooLarge) {
				return frameLimitEnding(cursor, envelope)
			}
			return subscriptionEnding{}
		}
		cursor = cursor.advance(envelope)
	}
}

func (s *Server) sendShutdownMode(ctx context.Context, lines chan<- outLine, line envelopeLine, envelope protocol.Envelope) error {
	var started struct {
		Mode protocol.ShutdownMode `json:"mode"`
	}
	if envelope.DecodePayload(&started) != nil {
		return ErrLineTooLarge
	}
	envelope.Payload, _ = json.Marshal(started)
	data, err := json.Marshal(envelope)
	if err != nil {
		return ErrLineTooLarge
	}
	line.Envelope = data
	return s.send(ctx, lines, line)
}

func runEventSequence(envelope protocol.Envelope) *uint64 {
	if envelope.RunID == "" {
		return nil
	}
	return envelope.Sequence
}

func (cursor runCursor) advance(envelope protocol.Envelope) runCursor {
	if envelope.RunID == "" {
		return cursor
	}
	next := uint64(0)
	if envelope.Sequence != nil {
		next = *envelope.Sequence
	}
	if envelope.RunID != cursor.run || next > cursor.sequence {
		return runCursor{run: envelope.RunID, sequence: next}
	}
	return cursor
}

func streamFailure(cursor runCursor) subscriptionEnding {
	return subscriptionEnding{kind: subscriptionFailed, cursor: cursor, message: "the run's event stream failed; resume with a cursor after this sequence"}
}

func frameLimitEnding(cursor runCursor, envelope protocol.Envelope) subscriptionEnding {
	if envelope.RunID == "" {
		const message = "session event too large; read state, then resume the run if present"
		if cursor.run == "" {
			return subscriptionEnding{kind: subscriptionFailed, message: message}
		}
		return subscriptionEnding{kind: subscriptionFrameLimit, cursor: cursor, message: message}
	}
	sequence := cursor.sequence
	if envelope.Sequence != nil {
		sequence = *envelope.Sequence
	}
	return subscriptionEnding{
		kind:    subscriptionFrameLimit,
		cursor:  runCursor{run: envelope.RunID, sequence: sequence},
		message: "envelope exceeds the frame limit; the subscription ended — resume with a cursor after this sequence to continue past it",
	}
}

func (s *Server) writeSubscriptionEnding(ctx context.Context, lines chan<- outLine, id int64, session protocol.SessionID, ending subscriptionEnding) {
	run, sequence := string(ending.cursor.run), ending.cursor.sequence
	switch ending.kind {
	case subscriptionQuiet:
	case subscriptionOverflow:
		s.endSubscription(ctx, lines, id,
			overflowLine{Event: signalOverflow, ID: id, SessionID: string(session), RunID: run,
				LastSequence: sequence, Message: "event stream consumer fell behind; resume with a cursor after this sequence"},
			overflowLine{Event: signalOverflow, ID: id, LastSequence: sequence})
	case subscriptionClosed:
		s.endSubscription(ctx, lines, id,
			sessionClosedLine{Event: signalSessionClosed, ID: id, SessionID: string(session), Message: "the session is closed"},
			sessionClosedLine{Event: signalSessionClosed, ID: id})
	case subscriptionFailed:
		s.endSubscription(ctx, lines, id,
			streamFailedLine{Event: signalStreamFailed, ID: id, SessionID: string(session), RunID: run, Sequence: sequence, Message: ending.message},
			streamFailedLine{Event: signalStreamFailed, ID: id, Sequence: sequence})
	case subscriptionFrameLimit:
		s.endSubscription(ctx, lines, id,
			frameLimitLine{Event: signalFrameLimit, ID: id, SessionID: string(session), RunID: run, Sequence: sequence, Message: ending.message},
			frameLimitLine{Event: signalFrameLimit, ID: id, Sequence: sequence})
	}
}

func (s *Server) announceJoin(ctx context.Context, lines chan<- outLine, entry *serve.Session, id int64, run protocol.RunID, joined uint64) error {
	err := s.send(ctx, lines, subscribedLine{
		Event: signalSubscribed, ID: id, SessionID: string(entry.ID()),
		RunID: string(run), JoinedAfter: joined,
		Message: "the subscription begins after this sequence; resubscribe with a cursor at or before it to replay what preceded this point",
	})
	if !errors.Is(err, ErrLineTooLarge) {
		return err
	}
	s.logger.Printf("servestdio: subscription %d: %v", id, err)
	if err := s.send(ctx, lines, subscribedLine{Event: signalSubscribed, ID: id, JoinedAfter: joined}); !errors.Is(err, ErrLineTooLarge) {
		return err
	}
	s.logger.Printf("servestdio: subscription %d: the join point does not fit the frame limit", id)
	return nil
}

func (s *Server) endSubscription(ctx context.Context, lines chan<- outLine, id int64, full, minimal any) {
	err := s.send(ctx, lines, full)
	if err == nil {
		return
	}
	s.logger.Printf("servestdio: subscription %d: %v", id, err)
	if !errors.Is(err, ErrLineTooLarge) {

		return
	}
	if minimalErr := s.send(ctx, lines, minimal); minimalErr != nil {
		s.logger.Printf("servestdio: subscription %d: %v", id, minimalErr)
	}
}

func (s *Server) gateRequest(payload json.RawMessage, want ...protocol.EnvelopeType) (protocol.Envelope, *wireError) {
	if len(payload) == 0 || string(payload) == "null" {
		return protocol.Envelope{}, &wireError{Code: "invalid_request", Message: "the op requires a \"request\" envelope"}
	}
	if len(payload) > maxEnvelopeBytes {
		return protocol.Envelope{}, &wireError{Code: "request_too_large", Message: "request envelope exceeds the daemon limit"}
	}
	value, err := decodeObject(payload)
	if err != nil {
		return protocol.Envelope{}, &wireError{Code: "malformed_json", Message: trimMessage(err.Error())}
	}
	if value["protocol"] == protocol.RetiredProtocol && value["version"] == protocol.RetiredVersion {
		return protocol.Envelope{}, &wireError{Code: "unsupported_version", Message: protocol.RetiredMessage}
	}
	if err := s.schema.Validate(value); err != nil {
		return protocol.Envelope{}, &wireError{Code: "schema_invalid", Message: trimMessage(err.Error())}
	}
	envelope, err := protocol.ParseEnvelope(payload)
	if err != nil {
		return protocol.Envelope{}, &wireError{Code: "malformed_json", Message: trimMessage(err.Error())}
	}
	if len(want) > 0 && !slices.Contains(want, envelope.Type) {
		return protocol.Envelope{}, &wireError{Code: "type_mismatch", Message: fmt.Sprintf("op expects %s, got %s", envelopeTypes(want), envelope.Type)}
	}
	return envelope, nil
}

func decodeObject(data []byte) (map[string]any, error) {
	decoder := json.NewDecoder(bytes.NewReader(data))
	decoder.UseNumber()
	var value any
	if err := decoder.Decode(&value); err != nil {
		return nil, err
	}
	if _, err := decoder.Token(); err != io.EOF {
		return nil, errors.New("the request envelope is followed by more JSON")
	}
	object, ok := value.(map[string]any)
	if !ok {
		return nil, errors.New("the request envelope is not an object")
	}
	return object, nil
}

func (s *Server) lookupSession(id string) (*serve.Session, *wireError) {
	entry, err := s.hub.Session(protocol.SessionID(id))
	if err != nil {
		return nil, &wireError{Code: "unknown_session", Message: trimMessage(err.Error())}
	}
	return entry, nil
}

func (s *Server) nextID(kind string) string {
	return fmt.Sprintf("oxap-%s-%d", kind, s.nextIDValue.Add(1))
}

func envelopeTypes(types []protocol.EnvelopeType) string {
	names := make([]string, len(types))
	for index, typ := range types {
		names[index] = string(typ)
	}
	return strings.Join(names, " or ")
}

func envelopeResult(envelope protocol.Envelope) (json.RawMessage, *wireError) {
	return marshalResult(envelope)
}

func marshalResult(value any) (json.RawMessage, *wireError) {
	data, err := json.Marshal(value)
	if err != nil {
		return nil, internalError(err)
	}
	return data, nil
}

func internalError(err error) *wireError {
	return &wireError{Code: "internal", Message: trimMessage(err.Error())}
}

func adapterMessage(err error) string {
	return trimMessage(err.Error())
}

func trimMessage(message string) string {
	const limit = 300
	runes := []rune(message)
	if len(runes) <= limit {
		return message
	}
	return string(runes[:limit]) + "…"
}

func (s *Server) serveOpen(ctx context.Context, run *runState, request requestLine, lines chan<- outLine) protocol.SessionID {
	if !subscribesAtOpen(request) {
		result, subscription, werr := s.openOp(ctx, request, nil)
		if subscription != nil {
			subscription.Close()
		}
		s.respond(ctx, lines, request, result, werr)
		return protocol.SessionID(openedSession(result))
	}
	stream, outcome, why := run.attach(*request.ID)
	switch outcome {
	case closedToWork:
		s.respond(ctx, lines, request, nil, &wireError{Code: "request_cancelled", Message: "shutdown began before the subscription started"})
		return ""
	case refused:
		s.respond(ctx, lines, request, nil, &wireError{Code: "busy", Message: why + "; a subscription ends when the host unsubscribes it, at an overflow or stream failure, or when its session closes — send this request again once one has"})
		return ""
	}
	result, subscription, werr := s.openOp(ctx, request, stream.ctx)
	opened := protocol.SessionID(openedSession(result))
	if subscription == nil {
		run.detach(stream)
		s.respond(ctx, lines, request, result, werr)
		return opened
	}
	if !s.respond(ctx, lines, request, result, werr) {
		run.detach(stream)
		subscription.Close()
		return opened
	}
	entry, lookupErr := s.hub.Session(opened)
	if lookupErr != nil {
		run.detach(stream)
		subscription.Close()
		return opened
	}
	go func() {
		defer run.detach(stream)
		s.pump(stream.ctx, entry, subscription, *request.ID, 0, lines)
	}()
	return opened
}

func subscribesAtOpen(request requestLine) bool {
	var envelope protocol.Envelope
	if err := json.Unmarshal(request.Request, &envelope); err != nil {
		return false
	}
	var payload protocol.SessionOpenRequest
	if err := envelope.DecodePayload(&payload); err != nil {
		return false
	}
	return payload.Subscribe
}

func openedSession(result json.RawMessage) string {
	var envelope protocol.Envelope
	if err := json.Unmarshal(result, &envelope); err != nil {
		return ""
	}
	return string(envelope.SessionID)
}
