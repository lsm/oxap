package client

import (
	"context"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"sync"

	"github.com/lsm/oxap/go/protocol"
)

type Session struct {
	client  *Client
	id      protocol.SessionID
	adapter string

	steerMu     sync.Mutex
	outstanding map[protocol.EnvelopeID]bool
	heldSteers  map[protocol.EnvelopeID]map[*EventStream][]protocol.Envelope
}

func (s *Session) beginSubmit(id protocol.EnvelopeID) {
	s.steerMu.Lock()
	defer s.steerMu.Unlock()
	if s.outstanding == nil {
		s.outstanding = make(map[protocol.EnvelopeID]bool)
		s.heldSteers = make(map[protocol.EnvelopeID]map[*EventStream][]protocol.Envelope)
	}
	s.outstanding[id] = true
}

func (s *Session) endSubmit(id protocol.EnvelopeID) {
	s.steerMu.Lock()
	defer s.steerMu.Unlock()
	if !s.outstanding[id] {
		return
	}
	delete(s.outstanding, id)
	for stream, held := range s.heldSteers[id] {
		if len(held) == 0 {
			continue
		}
		stream.releaseSteer(held)
	}
	delete(s.heldSteers, id)
}

func (s *Session) holdSteer(stream *EventStream, envelope protocol.Envelope) bool {
	request := steerSettlementRequest(envelope)
	if request == "" {
		return false
	}
	s.steerMu.Lock()
	defer s.steerMu.Unlock()
	if !s.outstanding[request] {
		return false
	}
	held := s.heldSteers[request]
	if held == nil {
		held = make(map[*EventStream][]protocol.Envelope)
		s.heldSteers[request] = held
	}
	held[stream] = append(held[stream], envelope)
	return true
}

func (es *EventStream) releaseSteer(held []protocol.Envelope) {
	es.released = append(es.released, held...)
	if es.wake != nil {
		close(es.wake)
		es.wake = nil
	}
}

func (es *EventStream) takeSteer() (protocol.Envelope, chan struct{}, bool) {
	s := es.session
	s.steerMu.Lock()
	defer s.steerMu.Unlock()
	if es.wake == nil {
		es.wake = make(chan struct{})
	}
	if len(es.released) == 0 {
		return protocol.Envelope{}, es.wake, false
	}
	envelope := es.released[0]
	es.released = es.released[1:]
	return envelope, es.wake, true
}

func steerSettlementRequest(envelope protocol.Envelope) protocol.EnvelopeID {
	switch envelope.Type {
	case protocol.TypeRunSteerApplied:
		var payload protocol.RunSteerAppliedPayload
		if err := envelope.DecodePayload(&payload); err != nil {
			return ""
		}
		return payload.RequestID
	case protocol.TypeRunSteerDropped:
		var payload protocol.RunSteerDroppedPayload
		if err := envelope.DecodePayload(&payload); err != nil {
			return ""
		}
		return payload.RequestID
	}
	return ""
}

func (s *Session) ID() protocol.SessionID { return s.id }

func (s *Session) Adapter() string { return s.adapter }

type SubmitOption func(*protocol.Envelope)

func WithEnvelopeID(id protocol.EnvelopeID) SubmitOption {
	return func(envelope *protocol.Envelope) {
		envelope.ID = id
	}
}

func (s *Session) Submit(ctx context.Context, request protocol.MessageSubmitRequest, options ...SubmitOption) (protocol.MessageSubmitResponse, error) {
	var admission protocol.MessageSubmitResponse
	if err := s.scope(&request.SessionID); err != nil {
		return admission, err
	}
	envelope, err := s.client.envelope(protocol.TypeSessionMessageSubmitRequest, request)
	if err != nil {
		return admission, err
	}
	for _, option := range options {
		option(&envelope)
	}
	envelope.SessionID = s.id
	s.beginSubmit(envelope.ID)
	response, err := s.client.exchange(ctx, http.MethodPost, s.path("/submit"), &envelope, protocol.TypeSessionMessageSubmitResponse)
	if err != nil {
		s.endSubmit(envelope.ID)
		return admission, err
	}
	defer s.endSubmit(envelope.ID)
	if err := response.DecodePayload(&admission); err != nil {
		return admission, err
	}
	if err := s.bindResponse(s.path("/submit"), response, admission.SessionID, true); err != nil {
		return protocol.MessageSubmitResponse{}, err
	}
	if err := s.bindRun(s.path("/submit"), response, admission.RunID); err != nil {
		return protocol.MessageSubmitResponse{}, err
	}
	return admission, nil
}

type ToolsOption func(*protocol.ToolsListRequest)

func AllowDegradedTools(keys ...string) ToolsOption {
	return func(request *protocol.ToolsListRequest) {
		request.AllowDegradedFeatures = append(request.AllowDegradedFeatures, keys...)
	}
}

type ToolCatalog struct {
	Revision string

	Tools protocol.ToolsListResponse
}

func (s *Session) Tools(ctx context.Context, options ...ToolsOption) (ToolCatalog, error) {
	var listing ToolCatalog
	request := protocol.ToolsListRequest{SessionID: s.id}
	for _, option := range options {
		option(&request)
	}
	path := s.path("/tools")
	if len(request.AllowDegradedFeatures) > 0 {
		query := url.Values{}
		for _, key := range request.AllowDegradedFeatures {
			query.Add("allow_degraded", key)
		}
		path += "?" + query.Encode()
	}
	response, err := s.client.exchange(ctx, http.MethodGet, path, nil, protocol.TypeActionToolsListResponse)
	if err != nil {
		return ToolCatalog{}, err
	}

	if response.CapabilityRevision == "" {
		return ToolCatalog{}, fmt.Errorf("client: %s response carries no capability revision", s.path("/tools"))
	}
	if err := response.DecodePayload(&listing.Tools); err != nil {
		return ToolCatalog{}, err
	}

	if err := s.bindResponse(s.path("/tools"), response, listing.Tools.SessionID, true); err != nil {
		return ToolCatalog{}, err
	}
	listing.Revision = response.CapabilityRevision
	return listing, nil
}

type SkillsOption func(*protocol.SkillsListRequest)

func AllowDegradedSkills(keys ...string) SkillsOption {
	return func(request *protocol.SkillsListRequest) {
		request.AllowDegradedFeatures = append(request.AllowDegradedFeatures, keys...)
	}
}

type SkillCatalog struct {
	Revision string

	Skills protocol.SkillsListResponse
}

func (s *Session) Skills(ctx context.Context, options ...SkillsOption) (SkillCatalog, error) {
	var listing SkillCatalog
	request := protocol.SkillsListRequest{SessionID: s.id}
	for _, option := range options {
		option(&request)
	}
	path := s.path("/skills")
	if len(request.AllowDegradedFeatures) > 0 {
		query := url.Values{}
		for _, key := range request.AllowDegradedFeatures {
			query.Add("allow_degraded", key)
		}
		path += "?" + query.Encode()
	}
	response, err := s.client.exchange(ctx, http.MethodGet, path, nil, protocol.TypeSkillsListResponse)
	if err != nil {
		return SkillCatalog{}, err
	}

	if response.CapabilityRevision == "" {
		return SkillCatalog{}, fmt.Errorf("client: %s response carries no capability revision", s.path("/skills"))
	}
	if err := response.DecodePayload(&listing.Skills); err != nil {
		return SkillCatalog{}, err
	}

	if err := s.bindResponse(s.path("/skills"), response, listing.Skills.SessionID, true); err != nil {
		return SkillCatalog{}, err
	}
	listing.Revision = response.CapabilityRevision
	return listing, nil
}

func (s *Session) ResolvePermission(ctx context.Context, request protocol.PermissionResolveRequest) error {
	if err := s.scope(&request.SessionID); err != nil {
		return err
	}
	if request.RespondedBy == "" {
		request.RespondedBy = s.client.participant
	}
	envelope, err := s.client.envelope(protocol.TypeActionPermissionResolveRequest, request)
	if err != nil {
		return err
	}
	envelope.SessionID, envelope.RunID = s.id, request.RunID
	response, err := s.client.exchange(ctx, http.MethodPost, s.path("/resolve"), &envelope, protocol.TypeActionPermissionResolveResponse)
	if err != nil {
		return err
	}
	var resolved protocol.PermissionResolveResponse
	if err := response.DecodePayload(&resolved); err != nil {
		return err
	}
	return s.bindResolution(response, resolved.SessionID, resolved.RunID, resolved.InteractionID, request.InteractionID)
}

func (s *Session) ResolveInput(ctx context.Context, request protocol.UserInputResolveRequest) error {
	if err := s.scope(&request.SessionID); err != nil {
		return err
	}
	if request.RespondedBy == "" {
		request.RespondedBy = s.client.participant
	}
	envelope, err := s.client.envelope(protocol.TypeUserInputResolveRequest, request)
	if err != nil {
		return err
	}
	envelope.SessionID, envelope.RunID = s.id, request.RunID
	response, err := s.client.exchange(ctx, http.MethodPost, s.path("/resolve"), &envelope, protocol.TypeUserInputResolveResponse)
	if err != nil {
		return err
	}
	var resolved protocol.UserInputResolveResponse
	if err := response.DecodePayload(&resolved); err != nil {
		return err
	}
	return s.bindResolution(response, resolved.SessionID, resolved.RunID, resolved.InteractionID, request.InteractionID)
}

func (s *Session) Cancel(ctx context.Context, runID protocol.RunID) (protocol.RunCancelResponse, error) {
	var ack protocol.RunCancelResponse
	request, err := s.client.envelope(protocol.TypeRunCancelRequest, protocol.RunCancelRequest{SessionID: s.id, RunID: runID})
	if err != nil {
		return ack, err
	}
	request.SessionID, request.RunID = s.id, runID
	response, err := s.client.exchange(ctx, http.MethodPost, s.path("/cancel"), &request, protocol.TypeRunCancelResponse)
	if err != nil {
		return ack, err
	}
	if err := response.DecodePayload(&ack); err != nil {
		return ack, err
	}
	if err := s.bindResponse(s.path("/cancel"), response, ack.SessionID, true); err != nil {
		return protocol.RunCancelResponse{}, err
	}
	if err := s.bindRun(s.path("/cancel"), response, ack.RunID); err != nil {
		return protocol.RunCancelResponse{}, err
	}
	return ack, nil
}

func (s *Session) State(ctx context.Context) (protocol.SessionState, error) {
	var state protocol.SessionState
	path := s.path("/state")
	response, err := s.client.exchange(ctx, http.MethodGet, path, nil, protocol.TypeSessionStateResponse)
	if err != nil {
		return protocol.SessionState{}, err
	}
	if err := response.DecodePayload(&state); err != nil {
		return protocol.SessionState{}, err
	}

	if err := s.bindResponse(path, response, state.SessionID, true); err != nil {
		return protocol.SessionState{}, err
	}
	return state, nil
}

func (s *Session) bindResolution(response protocol.Envelope, payloadScope protocol.SessionID, payloadRun protocol.RunID, answered, asked protocol.InteractionID) error {
	if err := s.bindResponse(s.path("/resolve"), response, payloadScope, true); err != nil {
		return err
	}
	if err := s.bindRun(s.path("/resolve"), response, payloadRun); err != nil {
		return err
	}
	if answered != asked {
		return fmt.Errorf("client: %s response resolves interaction %q, want %q", s.path("/resolve"), answered, asked)
	}
	return nil
}

func (s *Session) bindResponse(path string, response protocol.Envelope, payloadScope protocol.SessionID, required bool) error {
	if response.SessionID != s.id {
		return fmt.Errorf("client: %s response is scoped to session %q, want %q", path, response.SessionID, s.id)
	}
	if payloadScope == "" && !required {
		return nil
	}
	if payloadScope != response.SessionID {
		return fmt.Errorf("client: %s payload names session %q, envelope %q", path, payloadScope, response.SessionID)
	}
	return nil
}

func (s *Session) bindRun(path string, response protocol.Envelope, payloadRun protocol.RunID) error {
	if payloadRun == "" {
		return nil
	}
	if payloadRun != response.RunID {
		return fmt.Errorf("client: %s payload names run %q, envelope %q", path, payloadRun, response.RunID)
	}
	return nil
}

type ModelsOption func(*url.Values)

func AllowDegraded(keys ...string) ModelsOption {
	return func(query *url.Values) {
		for _, key := range keys {
			query.Add("allow_degraded", key)
		}
	}
}

type Catalog struct {
	Revision string

	Models protocol.ModelsResponse
}

func (s *Session) Models(ctx context.Context, options ...ModelsOption) (Catalog, error) {
	var listing Catalog
	response, err := s.client.exchange(ctx, http.MethodGet, s.modelsPath(options...), nil, protocol.TypeModelsResponse)
	if err != nil {
		return listing, err
	}

	if response.SessionID != s.id {
		return listing, fmt.Errorf("client: %s response is scoped to session %q, want %q", s.path("/models"), response.SessionID, s.id)
	}

	if response.CapabilityRevision == "" {
		return listing, fmt.Errorf("client: %s response carries no capability revision", s.path("/models"))
	}
	if err := response.DecodePayload(&listing.Models); err != nil {
		return listing, err
	}
	if listing.Models.SessionID != response.SessionID {
		return listing, fmt.Errorf("client: %s payload names session %q, envelope %q", s.path("/models"), listing.Models.SessionID, response.SessionID)
	}
	listing.Revision = response.CapabilityRevision
	return listing, nil
}

func (s *Session) modelsPath(options ...ModelsOption) string {
	query := url.Values{}
	for _, option := range options {
		option(&query)
	}
	if len(query) == 0 {
		return s.path("/models")
	}
	return s.path("/models") + "?" + query.Encode()
}

func (s *Session) Close(ctx context.Context) error {
	request, err := http.NewRequestWithContext(ctx, http.MethodPost, s.client.url(s.path("/close")), nil)
	if err != nil {
		return err
	}
	request.Header.Set("Accept", "application/json")
	response, err := s.client.http.Do(request)
	if err != nil {
		return fmt.Errorf("client: close session %s: %w", s.id, err)
	}
	defer response.Body.Close()
	body, err := io.ReadAll(response.Body)
	if err != nil {
		return fmt.Errorf("client: read close response: %w", err)
	}
	if response.StatusCode != http.StatusNoContent {
		if err := s.client.failureError(response, body); err != nil {
			return err
		}

		return &ServerError{
			Status:  response.StatusCode,
			Message: fmt.Sprintf("close returned status %d, want %d No Content", response.StatusCode, http.StatusNoContent),
		}
	}
	return nil
}

func (s *Session) scope(sessionID *protocol.SessionID) error {
	switch *sessionID {
	case "":
		*sessionID = s.id
	case s.id:
	default:
		return fmt.Errorf("client: request session_id %q does not match session %q", *sessionID, s.id)
	}
	return nil
}

func (s *Session) path(suffix string) string {
	return "/sessions/" + url.PathEscape(string(s.id)) + suffix
}

func FinalText(envelope protocol.Envelope) (string, bool) {
	if envelope.Type != protocol.TypeRunCompleted {
		return "", false
	}
	var payload protocol.RunCompletedPayload
	if err := envelope.DecodePayload(&payload); err != nil {
		return "", false
	}
	return payload.FinalResponse.Content.Text()
}
