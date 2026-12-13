package appserver

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"sort"
	"strconv"
	"strings"
	"sync"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/codex/appserver/internal/native"
	"github.com/lsm/oxap/go/adapter/codex/appserver/internal/rpc"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/validation"
)

type session struct {
	threadResume native.ThreadResumeParams
	selection    toolSelection
	threadClosed chan struct{}

	mu       sync.Mutex
	opMu     sync.Mutex
	emitMu   sync.Mutex
	listMu   sync.Mutex
	client   Client
	clock    adapter.Clock
	ids      adapter.IDGenerator
	capacity int

	participant    protocol.ParticipantID
	threadID       string
	skillDirectory string
	model          string
	images         imageModels
	frameLimit     int
	revision       string
	effort         string
	threadUsage    native.TokenUsageBreakdown
	state          protocol.SessionState
	closed         bool
	active         *runState
	runs           map[protocol.RunID]*runState
	turns          map[string]protocol.RunID
	items          map[string]itemBinding
	servedTools    map[string]string
	interactions   map[protocol.InteractionID]*interactionBinding
	nextOrder      uint64
	journal        []protocol.Envelope
	stop           chan struct{}
}

type runState struct {
	compactStart   chan struct{}
	compactAck     chan struct{}
	cancelCompact  context.CancelFunc
	compaction     protocol.CompactionID
	compactItem    string
	overflow       bool
	id             protocol.RunID
	turnID         string
	blockedSkills  []string
	status         protocol.RunStatus
	nextSequence   uint64
	started        bool
	terminal       bool
	cancelPending  bool
	cancelInFlight chan struct{}
	messageID      protocol.MessageID
	model          string
	text           string
	schema         *validation.OutputSchema
	finalText      *string
	usage          *protocol.Usage
	usageBase      native.TokenUsageBreakdown
	subscribers    []*subscriber
}

const liveStreamCapacity = 32

type subscriber struct {
	stream   chan adapter.Result
	detached bool
}

type itemBinding struct {
	runID      protocol.RunID
	toolCallID protocol.ToolCallID
	name       string
	source     string
	arguments  json.RawMessage
	nativeItem json.RawMessage
	started    bool
	terminal   bool
	order      uint64
}

type interactionKind uint8

const (
	permissionInteraction interactionKind = iota + 1
	inputInteraction
)

type interactionBinding struct {
	kind              interactionKind
	runID             protocol.RunID
	toolCallID        protocol.ToolCallID
	requestedBy       protocol.ParticipantID
	respondedBy       protocol.ParticipantID
	request           *rpc.IncomingRequest
	resolved          bool
	questions         []protocol.InputQuestion
	optionLabels      map[string]map[string]string
	permissionChoices map[string]bool
	elicitation       bool
	order             uint64
}

func (session *session) Submit(ctx context.Context, submit adapter.SubmitRequest) (protocol.MessageSubmitResponse, adapter.EventStream, error) {
	request := submit.Request
	session.opMu.Lock()
	defer session.opMu.Unlock()
	if err := ctx.Err(); err != nil {
		return protocol.MessageSubmitResponse{}, nil, err
	}

	if err := adapter.RefuseUnadvertisedControls(request, protocol.FeatureModelSelection, protocol.FeatureStructuredOutput, protocol.FeatureToolSelection, protocol.FeatureSkillSelection); err != nil {
		return protocol.MessageSubmitResponse{}, nil, err
	}

	model := session.model
	if request.ModelID != nil {
		if *request.ModelID == "" {
			return protocol.MessageSubmitResponse{}, nil, &adapter.ModelNotFoundError{}
		}
		model = *request.ModelID
	}
	var schema *validation.OutputSchema
	if len(request.OutputSchema) != 0 {
		compiled, err := validation.CompileOutputSchema(request.OutputSchema)
		if err != nil {
			return protocol.MessageSubmitResponse{}, nil, &adapter.UnsupportedControlError{Feature: protocol.FeatureStructuredOutput, Reason: adapter.ControlUnsatisfiable, Field: "output_schema", Detail: err.Error()}
		}
		schema = compiled
	}
	if request.SessionID != session.state.SessionID || len(request.Messages) == 0 {
		return protocol.MessageSubmitResponse{}, nil, adapter.ErrInvalidSubmission
	}
	if request.Delivery != "" && request.Delivery != protocol.DeliveryAuto {
		return protocol.MessageSubmitResponse{}, nil, fmt.Errorf("%w: delivery %q", adapter.ErrInvalidSubmission, request.Delivery)
	}
	if slices.ContainsFunc(request.AllowDegradedFeatures, func(key string) bool {
		return key != protocol.FeatureToolSelection && key != protocol.FeatureSkillSelection
	}) || len(request.Metadata) != 0 {
		return protocol.MessageSubmitResponse{}, nil, fmt.Errorf("%w: degraded-feature consent and metadata are not supported", adapter.ErrInvalidSubmission)
	}
	input, hasImages, err := nativeInput(request.Messages)
	if err != nil {
		return protocol.MessageSubmitResponse{}, nil, err
	}
	if hasImages {
		model, err = session.imageModel(model)
		if err != nil {
			return protocol.MessageSubmitResponse{}, nil, err
		}
	}
	session.mu.Lock()
	if session.closed {
		session.mu.Unlock()
		return protocol.MessageSubmitResponse{}, nil, adapter.ErrSessionClosed
	}
	if session.active != nil && !session.active.terminal {
		session.mu.Unlock()
		return protocol.MessageSubmitResponse{}, nil, adapter.ErrRunActive
	}
	base := session.threadUsage
	session.mu.Unlock()

	params := native.TurnStartParams{ThreadID: session.threadID, Input: input, Model: model, Effort: session.effort, OutputSchema: request.OutputSchema}
	var nativeResponse native.TurnStartResponse
	call := func() error {
		return session.client.Call(ctx, native.MethodTurnStart, params, &nativeResponse)
	}
	if hasImages {
		request, err := session.prepareImageTurn(params)
		if err != nil {
			return protocol.MessageSubmitResponse{}, nil, err
		}
		client := session.client.(*processClient)
		call = func() error { return client.Process.Client.CallPrepared(ctx, request, &nativeResponse) }
	}
	if err := session.applyRunPolicy(ctx, request); err != nil {
		return protocol.MessageSubmitResponse{}, nil, err
	}
	messageIDs := make([]protocol.MessageID, len(request.Messages))
	for index, message := range request.Messages {
		messageIDs[index] = message.ID
		if message.ID == "" {
			messageIDs[index] = protocol.MessageID(session.ids.NewID("message"))
		}
	}
	run := &runState{
		id: protocol.RunID(session.ids.NewID("run")), status: protocol.RunQueued,
		nextSequence: 1, messageID: protocol.MessageID(session.ids.NewID("message")),
		model: model, schema: schema, usageBase: base, blockedSkills: session.selection.skills,
	}
	stream := make(chan adapter.Result, liveStreamCapacity+1)
	run.subscribers = append(run.subscribers, &subscriber{stream: stream})

	session.mu.Lock()
	session.active = run
	session.state.Status = protocol.SessionQueued
	session.state.ActiveRunID = run.id

	session.state.UpdatedAtMS = session.clock.Now().UnixMilli()
	session.mu.Unlock()
	if err := call(); err != nil {
		session.mu.Lock()
		session.active = nil
		session.state.ActiveRunID = ""
		if session.client.Err() != nil {

			session.closed = true
			session.state.Status = protocol.SessionClosed
			close(session.stop)
		} else {

			session.state.Status = protocol.SessionIdle
		}
		session.mu.Unlock()
		return protocol.MessageSubmitResponse{}, nil, fmt.Errorf("start Codex turn: %w", err)
	}
	if nativeResponse.Turn.ID == "" {

		session.mu.Lock()
		session.active = nil
		session.closed = true
		session.state.Status = protocol.SessionClosed
		session.state.ActiveRunID = ""
		close(session.stop)
		session.mu.Unlock()
		return protocol.MessageSubmitResponse{}, nil, fmt.Errorf("%w: turn/start returned no turn id", ErrNativeProtocol)
	}
	run.turnID = nativeResponse.Turn.ID
	session.mu.Lock()
	session.effort = ""
	session.runs[run.id] = run
	session.turns[run.turnID] = run.id
	session.mu.Unlock()

	return protocol.MessageSubmitResponse{
		SessionID: session.state.SessionID, Accepted: true,
		SubmissionID:      protocol.SubmissionID(session.ids.NewID("submission")),
		RequestedDelivery: protocol.DeliveryAuto, EffectiveDelivery: protocol.DeliveryStart,
		DeliveryResolution: "session_idle", Admission: protocol.AdmissionStarted,

		RunID: run.id, Status: protocol.RunRunning, ModelID: run.model, MessageIDs: messageIDs,
	}, stream, nil
}

func (session *session) UpdateSettings(ctx context.Context, request protocol.SessionSettingsUpdateRequest) (protocol.SessionSettingsUpdateResponse, protocol.SessionState, error) {
	if err := ctx.Err(); err != nil {
		return protocol.SessionSettingsUpdateResponse{}, protocol.SessionState{}, err
	}
	if err := adapter.RefuseUnadvertisedLiveSettings(request, protocol.CapabilityDescriptor{Features: advertisedFeatures()}); err != nil {
		return protocol.SessionSettingsUpdateResponse{}, protocol.SessionState{}, err
	}
	session.opMu.Lock()
	defer session.opMu.Unlock()
	session.mu.Lock()
	defer session.mu.Unlock()
	switch {
	case session.closed:
		return protocol.SessionSettingsUpdateResponse{}, protocol.SessionState{}, adapter.ErrSessionClosed
	case request.SessionID != session.state.SessionID:
		return protocol.SessionSettingsUpdateResponse{}, protocol.SessionState{}, adapter.ErrRunNotFound
	case session.active != nil && !session.active.terminal:
		return protocol.SessionSettingsUpdateResponse{}, protocol.SessionState{}, adapter.ErrRunActive
	}
	response := protocol.SessionSettingsUpdateResponse{SessionID: session.state.SessionID}
	if request.ReasoningLevel != "" {
		session.effort = codexEffort(request.ReasoningLevel)
		response.PreviousReasoningLevel = session.state.ReasoningLevel
		session.state.ReasoningLevel = request.ReasoningLevel
		response.ReasoningLevel = request.ReasoningLevel
	}
	session.state.UpdatedAtMS = session.clock.Now().UnixMilli()
	return response, session.snapshot(), nil
}

func nativeInput(messages []protocol.Message) ([]native.UserInput, bool, error) {
	input := make([]native.UserInput, 0, len(messages))
	total := 0
	for _, message := range messages {
		if message.Role != protocol.RoleUser {
			return nil, false, fmt.Errorf("%w: role %q; turn/start accepts new user input only", ErrUnsupportedInput, message.Role)
		}
		if text, ok := message.Content.Text(); ok {
			input = append(input, native.UserInput{Type: "text", Text: text})
			continue
		}
		parts, ok := message.Content.Parts()
		if !ok || len(parts) == 0 {
			return nil, false, ErrUnsupportedInput
		}
		for _, part := range parts {
			switch part.Type {
			case protocol.ContentText:
				input = append(input, native.UserInput{Type: "text", Text: part.Text})
			case protocol.ContentImage:
				image, err := inlineImage(part.Image, &total)
				if err != nil {
					return nil, false, err
				}
				input = append(input, image)
			default:
				return nil, false, adapter.ErrInvalidSubmission
			}
		}
	}
	return input, total > 0, nil
}

func (session *session) snapshot() protocol.SessionState {
	state := session.state
	state.Sources = slices.Clone(state.Sources)
	return state
}

func (session *session) State(ctx context.Context) (protocol.SessionState, error) {
	if err := ctx.Err(); err != nil {
		return protocol.SessionState{}, err
	}
	session.mu.Lock()
	defer session.mu.Unlock()
	if session.closed {
		return session.snapshot(), adapter.ErrSessionClosed
	}
	return session.snapshot(), nil
}

func (session *session) Resolve(ctx context.Context, resolution adapter.InteractionResolution) error {
	session.opMu.Lock()
	defer session.opMu.Unlock()
	if err := ctx.Err(); err != nil {
		return err
	}
	session.mu.Lock()
	var id protocol.InteractionID
	if resolution.Permission != nil && resolution.Input == nil {
		id = resolution.Permission.InteractionID
	} else if resolution.Input != nil && resolution.Permission == nil {
		id = resolution.Input.InteractionID
	} else {
		session.mu.Unlock()
		return adapter.ErrInvalidResolution
	}
	binding := session.interactions[id]
	if binding == nil || binding.runID != resolution.RunID {
		session.mu.Unlock()
		return adapter.ErrInteractionNotFound
	}
	if binding.resolved {
		session.mu.Unlock()
		return adapter.ErrInteractionResolved
	}
	if resolution.RespondedBy != binding.respondedBy {
		session.mu.Unlock()
		return adapter.ErrWrongResponder
	}
	run := session.runs[binding.runID]
	if run == nil || run.terminal {
		session.mu.Unlock()
		return adapter.ErrInteractionResolved
	}
	session.mu.Unlock()

	if binding.kind == permissionInteraction {
		request := resolution.Permission
		if request == nil || request.SessionID != session.state.SessionID || request.RunID != run.id || request.RequestedBy != binding.requestedBy || request.RespondedBy != binding.respondedBy || len(request.UpdatedArgumentsJSON) != 0 {
			return adapter.ErrInvalidResolution
		}
		granted, outcome, valid := permissionDecision(request.ChoiceID, binding.permissionChoices)
		if !valid || request.Granted != granted {
			return adapter.ErrInvalidResolution
		}
		var response any = native.ApprovalResponse{Decision: native.ApprovalDecision(request.ChoiceID)}
		if binding.elicitation {
			response = elicitationResponse(request.ChoiceID)
		}
		if err := binding.request.Respond(ctx, response); err != nil {
			return err
		}
		session.mu.Lock()
		binding.resolved = true
		session.mu.Unlock()
		payload := protocol.PermissionResolvedPayload{InteractionID: id, RequestedBy: binding.requestedBy, RespondedBy: binding.respondedBy, SessionID: session.state.SessionID, RunID: run.id, ToolCallID: binding.toolCallID, Outcome: outcome, ChoiceID: request.ChoiceID, Granted: &granted}
		return session.emit(run, protocol.TypeActionPermissionResolved, payload, false)
	}

	request := resolution.Input
	if request == nil || request.SessionID != session.state.SessionID || request.RunID != run.id || request.RequestedBy != binding.requestedBy || request.RespondedBy != binding.respondedBy {
		return adapter.ErrInvalidResolution
	}
	answers, err := nativeAnswers(binding, request.Answers)
	if err != nil {
		return err
	}
	if err := binding.request.Respond(ctx, native.UserInputResponse{Answers: answers}); err != nil {
		return err
	}
	session.mu.Lock()
	binding.resolved = true
	run.status = protocol.RunRunning
	session.state.Status = protocol.SessionRunning
	session.state.UpdatedAtMS = session.clock.Now().UnixMilli()
	session.mu.Unlock()
	payload := protocol.UserInputResolvedPayload{InteractionID: id, RequestedBy: binding.requestedBy, RespondedBy: binding.respondedBy, SessionID: session.state.SessionID, RunID: run.id, Status: protocol.InputSubmitted, Answers: request.Answers}
	if err := session.emit(run, protocol.TypeUserInputResolved, payload, false); err != nil {
		return err
	}
	return session.emit(run, protocol.TypeRunStatusUpdated, protocol.RunStatusUpdatedPayload{SessionID: session.state.SessionID, RunID: run.id, Status: protocol.RunRunning, UpdatedAtMS: session.clock.Now().UnixMilli()}, false)
}

func permissionDecision(choiceID string, available map[string]bool) (bool, protocol.InteractionOutcome, bool) {
	if !available[choiceID] {
		return false, "", false
	}
	switch choiceID {
	case "accept", "acceptForSession":
		return true, protocol.InteractionResolved, true
	case "decline":
		return false, protocol.InteractionRejected, true
	case "cancel":
		return false, protocol.InteractionCancelled, true
	default:
		return false, "", false
	}
}

func nativeAnswers(binding *interactionBinding, input []protocol.InputAnswer) (map[string]native.UserInputAnswer, error) {
	indexed, err := adapter.IndexInputAnswers(binding.questions, input)
	if err != nil {
		return nil, adapter.ErrInvalidResolution
	}

	if len(indexed) != len(binding.questions) {
		return nil, adapter.ErrInvalidResolution
	}
	answers := make(map[string]native.UserInputAnswer, len(input))
	for _, question := range binding.questions {
		answer := indexed[question.ID]
		if len(question.Options) == 0 {
			answers[question.ID] = native.UserInputAnswer{Answers: []string{answer.Text}}
			continue
		}
		label, exists := binding.optionLabels[question.ID][answer.SelectedOptionIDs[0]]
		if !exists {
			return nil, adapter.ErrInvalidResolution
		}
		answers[question.ID] = native.UserInputAnswer{Answers: []string{label}}
	}
	return answers, nil
}

func (session *session) Cancel(ctx context.Context, runID protocol.RunID) (protocol.RunCancelResponse, error) {
	if err := ctx.Err(); err != nil {
		return protocol.RunCancelResponse{}, err
	}
	for {
		session.opMu.Lock()
		session.mu.Lock()
		run := session.runs[runID]
		if run == nil {
			session.mu.Unlock()
			session.opMu.Unlock()
			return protocol.RunCancelResponse{}, adapter.ErrRunNotFound
		}
		if run.terminal {
			status := run.status
			session.mu.Unlock()
			session.opMu.Unlock()
			if status == protocol.RunCancelled {
				return protocol.RunCancelResponse{SessionID: session.state.SessionID, RunID: runID, Accepted: true, Status: status}, nil
			}
			return protocol.RunCancelResponse{}, &adapter.RunTerminalError{RunID: runID, Status: status}
		}
		if run.cancelPending {
			session.mu.Unlock()
			session.opMu.Unlock()
			return protocol.RunCancelResponse{SessionID: session.state.SessionID, RunID: runID, Accepted: true, Status: protocol.RunCancelling}, nil
		}
		if inFlight := run.cancelInFlight; inFlight != nil {
			session.mu.Unlock()
			session.opMu.Unlock()
			select {
			case <-inFlight:
				continue
			case <-ctx.Done():
				return protocol.RunCancelResponse{}, ctx.Err()
			}
		}
		run.cancelInFlight = make(chan struct{})
		inFlight := run.cancelInFlight
		turnID := run.turnID
		session.mu.Unlock()
		session.opMu.Unlock()

		err := session.client.Call(ctx, native.MethodTurnInterrupt, native.TurnInterruptParams{ThreadID: session.threadID, TurnID: turnID}, &native.TurnInterruptResponse{})

		session.opMu.Lock()
		session.mu.Lock()
		close(inFlight)
		run.cancelInFlight = nil
		live := err == nil && !run.terminal
		if live {
			run.cancelPending = true
			run.status = protocol.RunCancelling
		}
		session.mu.Unlock()
		if live {
			_ = session.emit(run, protocol.TypeRunStatusUpdated, protocol.RunStatusUpdatedPayload{SessionID: session.state.SessionID, RunID: run.id, Status: protocol.RunCancelling, UpdatedAtMS: session.clock.Now().UnixMilli()}, false)
		}
		session.opMu.Unlock()
		if err != nil {
			return protocol.RunCancelResponse{}, fmt.Errorf("interrupt Codex turn: %w", err)
		}
		return protocol.RunCancelResponse{SessionID: session.state.SessionID, RunID: runID, Accepted: true, Status: protocol.RunCancelling}, nil
	}
}

func (session *session) Resume(ctx context.Context, request adapter.ResumeRequest) (adapter.Recovery, adapter.EventStream, error) {
	if err := ctx.Err(); err != nil {
		return adapter.Recovery{}, nil, err
	}
	session.mu.Lock()
	defer session.mu.Unlock()
	run := session.runs[request.RunID]
	if run == nil {
		return adapter.Recovery{}, nil, adapter.ErrRunNotFound
	}
	latest := run.nextSequence - 1
	if request.AfterSequence > latest {
		return adapter.Recovery{}, nil, adapter.ErrReplayCursorFuture
	}
	var oldest uint64
	var suffix []protocol.Envelope
	for _, envelope := range session.journal {
		if envelope.RunID != run.id || envelope.Sequence == nil {
			continue
		}
		if oldest == 0 {
			oldest = *envelope.Sequence
		}
		if *envelope.Sequence > request.AfterSequence {
			suffix = append(suffix, envelope)
		}
	}
	recovery := adapter.Recovery{State: session.snapshot(), RunID: run.id, RequestedAfter: request.AfterSequence, ReplayedFrom: request.AfterSequence, ReplayedThrough: request.AfterSequence}
	stream := make(chan adapter.Result, len(suffix)+33)
	if request.AfterSequence < latest && (oldest == 0 || request.AfterSequence+1 < oldest) {
		recovery.ReplayGap = &adapter.ReplayGap{RequestedAfter: request.AfterSequence, OldestAvailable: oldest, LatestAvailable: latest}
		close(stream)
		return recovery, stream, recovery.ReplayGap
	}
	if len(suffix) > 0 {
		recovery.ReplayedFrom = *suffix[0].Sequence
		recovery.ReplayedThrough = *suffix[len(suffix)-1].Sequence
		for _, envelope := range suffix {
			stream <- adapter.Result{Envelope: cloneEnvelope(envelope)}
		}
	}
	if run.terminal {
		close(stream)
	} else {
		run.subscribers = append(run.subscribers, &subscriber{stream: stream})
	}
	return recovery, stream, nil
}

func (session *session) Close(ctx context.Context) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	session.opMu.Lock()
	defer session.opMu.Unlock()
	return session.closeWithOpLock()
}

func (session *session) closeWithOpLock() error {
	session.mu.Lock()
	if session.closed {
		session.mu.Unlock()
		return nil
	}
	if run := session.active; run != nil && !run.terminal && !run.awaitingCompactTurn() {
		session.mu.Unlock()
		return adapter.ErrRunActive
	}
	if run := session.active; run != nil && run.cancelCompact != nil {
		run.cancelCompact()
	}
	session.active = nil
	session.closed = true
	session.state.Status = protocol.SessionClosed
	session.state.ActiveRunID = ""
	close(session.stop)
	session.mu.Unlock()
	return session.client.Close()
}

func (session *session) dispatch() {
	for {
		select {
		case message := <-session.client.Inbound():

			switch {
			case message.Notification != nil:
				session.handleNotification(*message.Notification)
			case message.Request != nil:
				session.handleRequest(message.Request)
			}
		case <-session.client.Done():
			session.opMu.Lock()
			session.failActiveSettled("native_transport_closed", errorString(session.client.Err()), protocol.SettledByInferred)
			session.opMu.Unlock()
			return
		case <-session.stop:
			return
		}
	}
}

func (session *session) handleRequest(request *rpc.IncomingRequest) {
	session.opMu.Lock()
	defer session.opMu.Unlock()
	switch request.Method {
	case native.MethodCommandApproval, native.MethodFileApproval:
		threadID, turnID, itemID, reason, decisions, err := approvalScope(request.Method, request.Params)
		if err != nil || threadID != session.threadID {
			_ = request.RespondError(context.Background(), -32602, "invalid approval request scope", nil)
			return
		}
		run := session.runFor(threadID, turnID)
		if run == nil || !session.prepareEvent(run) {
			_ = request.RespondError(context.Background(), -32602, "approval request does not target the active run", nil)
			return
		}
		session.mu.Lock()
		item, exists := session.items[itemID]
		if !exists || item.runID != run.id || !item.started || item.terminal {
			session.mu.Unlock()
			_ = request.RespondError(context.Background(), -32602, "approval request does not target an active action", nil)
			return
		}
		interactionID := protocol.InteractionID(session.ids.NewID("interaction"))
		binding := &interactionBinding{kind: permissionInteraction, runID: run.id, toolCallID: item.toolCallID, requestedBy: endpointID, respondedBy: session.participant, request: request, permissionChoices: decisions, order: session.nextOrder}
		session.nextOrder++
		session.interactions[interactionID] = binding
		session.mu.Unlock()
		title := "Allow Codex action"
		if request.Method == native.MethodFileApproval {
			title = "Allow Codex file changes"
		}
		payload := protocol.PermissionRequestedPayload{InteractionID: interactionID, RequestedBy: binding.requestedBy, RespondedBy: binding.respondedBy, SessionID: session.state.SessionID, RunID: run.id, ToolCallID: binding.toolCallID, Title: title, Description: reason, Choices: permissionChoices(decisions), ArgumentsJSON: item.arguments}
		if err := session.emit(run, protocol.TypeActionPermissionRequested, payload, false); err != nil {
			session.mu.Lock()
			delete(session.interactions, interactionID)
			session.mu.Unlock()
			_ = request.RespondError(context.Background(), -32603, "failed to expose approval request", nil)
		}
	case native.MethodMcpElicitation:
		session.requestToolApproval(request)
	case native.MethodUserInput:
		var params native.UserInputRequestParams
		if json.Unmarshal(request.Params, &params) != nil || params.ThreadID != session.threadID || params.TurnID == "" || len(params.Questions) == 0 {
			_ = request.RespondError(context.Background(), -32602, "invalid user input request", nil)
			return
		}
		run := session.runFor(params.ThreadID, params.TurnID)
		if run == nil || !session.prepareEvent(run) {
			_ = request.RespondError(context.Background(), -32602, "user input does not target the active run", nil)
			return
		}
		questions := make([]protocol.InputQuestion, 0, len(params.Questions))
		optionLabels := make(map[string]map[string]string, len(params.Questions))
		seenQuestions := make(map[string]struct{}, len(params.Questions))
		for _, question := range params.Questions {
			if question.ID == "" || question.Question == "" || question.IsSecret {
				_ = request.RespondError(context.Background(), -32602, "invalid user input question", nil)
				return
			}
			if _, duplicate := seenQuestions[question.ID]; duplicate {
				_ = request.RespondError(context.Background(), -32602, "duplicate user input question id", nil)
				return
			}
			seenQuestions[question.ID] = struct{}{}
			kind := protocol.InputText
			var options []protocol.InputOption
			if question.Options != nil && len(*question.Options) > 0 {
				kind = protocol.InputSingleChoice
				labels := make(map[string]string, len(*question.Options))
				options = make([]protocol.InputOption, 0, len(*question.Options))
				for index, option := range *question.Options {
					optionID := fmt.Sprintf("option-%d", index+1)
					options = append(options, protocol.InputOption{ID: optionID, Label: option.Label, Description: option.Description})
					labels[optionID] = option.Label
				}

				optionLabels[question.ID] = labels
			}
			questions = append(questions, protocol.InputQuestion{ID: question.ID, Prompt: question.Question, Kind: kind, Required: true, Options: options})
		}
		session.mu.Lock()
		interactionID := protocol.InteractionID(session.ids.NewID("interaction"))
		binding := &interactionBinding{kind: inputInteraction, runID: run.id, toolCallID: protocol.ToolCallID(params.ItemID), requestedBy: endpointID, respondedBy: session.participant, request: request, questions: questions, optionLabels: optionLabels, order: session.nextOrder}
		session.nextOrder++
		session.interactions[interactionID] = binding
		run.status = protocol.RunWaitingForInput
		session.state.Status = protocol.SessionWaitingForInput
		session.state.UpdatedAtMS = session.clock.Now().UnixMilli()
		session.mu.Unlock()
		payload := protocol.UserInputRequestedPayload{InteractionID: interactionID, RequestedBy: binding.requestedBy, RespondedBy: binding.respondedBy, SessionID: session.state.SessionID, RunID: run.id, Title: "Codex needs input", Questions: questions}
		if err := session.emit(run, protocol.TypeUserInputRequested, payload, false); err != nil {
			session.mu.Lock()
			delete(session.interactions, interactionID)
			session.mu.Unlock()
			_ = request.RespondError(context.Background(), -32603, "failed to expose user input request", nil)
			return
		}
		_ = session.emit(run, protocol.TypeRunStatusUpdated, protocol.RunStatusUpdatedPayload{SessionID: session.state.SessionID, RunID: run.id, Status: protocol.RunWaitingForInput, PendingUserInputID: interactionID, UpdatedAtMS: session.clock.Now().UnixMilli()}, false)
	default:
		_ = request.RespondError(context.Background(), -32601, "unsupported Codex server request", map[string]string{"method": request.Method})
	}
}

func (session *session) requestToolApproval(request *rpc.IncomingRequest) {
	var params native.McpElicitationRequestParams
	if json.Unmarshal(request.Params, &params) != nil || params.Mode != "form" || params.Meta == nil || params.Meta.ApprovalKind != "mcp_tool_call" {
		_ = request.RespondError(context.Background(), -32601, "unsupported Codex server request", map[string]string{"method": request.Method})
		return
	}
	if params.ThreadID != session.threadID || params.TurnID == nil || *params.TurnID == "" {
		_ = request.RespondError(context.Background(), -32602, "invalid approval request scope", nil)
		return
	}
	run := session.runFor(params.ThreadID, *params.TurnID)
	if run == nil || !session.prepareEvent(run) {
		_ = request.RespondError(context.Background(), -32602, "approval request does not target the active run", nil)
		return
	}
	name := mcpToolName(params.ServerName, params.Meta.ToolName)
	session.mu.Lock()
	var item itemBinding
	found := false
	for _, candidate := range session.items {
		if candidate.runID != run.id || !candidate.started || candidate.terminal || candidate.name != name {
			continue
		}
		if found {
			session.mu.Unlock()
			_ = request.RespondError(context.Background(), -32602, "approval request does not target one active action", nil)
			return
		}
		item, found = candidate, true
	}
	if !found {
		session.mu.Unlock()
		_ = request.RespondError(context.Background(), -32602, "approval request does not target an active action", nil)
		return
	}
	decisions := map[string]bool{"accept": true, "decline": true, "acceptForSession": offersSession(params.Meta.Persist)}
	interactionID := protocol.InteractionID(session.ids.NewID("interaction"))
	binding := &interactionBinding{kind: permissionInteraction, runID: run.id, toolCallID: item.toolCallID, requestedBy: endpointID, respondedBy: session.participant, request: request, permissionChoices: decisions, elicitation: true, order: session.nextOrder}
	session.nextOrder++
	session.interactions[interactionID] = binding
	session.mu.Unlock()
	payload := protocol.PermissionRequestedPayload{InteractionID: interactionID, RequestedBy: binding.requestedBy, RespondedBy: binding.respondedBy, SessionID: session.state.SessionID, RunID: run.id, ToolCallID: binding.toolCallID, Title: "Allow Codex MCP tool call", Description: params.Message, Choices: permissionChoices(decisions), ArgumentsJSON: item.arguments}
	if err := session.emit(run, protocol.TypeActionPermissionRequested, payload, false); err != nil {
		session.mu.Lock()
		delete(session.interactions, interactionID)
		session.mu.Unlock()
		_ = request.RespondError(context.Background(), -32603, "failed to expose approval request", nil)
	}
}

func offersSession(raw json.RawMessage) bool {
	var single string
	if json.Unmarshal(raw, &single) == nil {
		return single == "session"
	}
	var list []string
	if json.Unmarshal(raw, &list) != nil {
		return false
	}
	for _, entry := range list {
		if entry == "session" {
			return true
		}
	}
	return false
}

func elicitationResponse(choice string) native.McpElicitationResponse {
	if choice == "acceptForSession" {
		return native.McpElicitationResponse{Action: "accept", Meta: &native.McpElicitationResponseMeta{Persist: "session"}}
	}
	return native.McpElicitationResponse{Action: choice}
}

func approvalScope(method string, raw json.RawMessage) (threadID, turnID, itemID, reason string, decisions map[string]bool, err error) {
	decisions = standardApprovalDecisions()
	switch method {
	case native.MethodCommandApproval:
		var params native.CommandApprovalParams
		if decodeErr := json.Unmarshal(raw, &params); decodeErr != nil || params.ThreadID == "" || params.TurnID == "" || params.ItemID == "" {
			return "", "", "", "", nil, adapter.ErrInvalidResolution
		}
		if params.Reason != nil {
			reason = *params.Reason
		}
		if len(params.AvailableDecisions) != 0 && string(params.AvailableDecisions) != "null" {
			var available []native.ApprovalDecision
			if decodeErr := json.Unmarshal(params.AvailableDecisions, &available); decodeErr != nil {
				return "", "", "", "", nil, adapter.ErrInvalidResolution
			}
			decisions = make(map[string]bool, len(available))
			for _, decision := range available {
				if _, _, valid := permissionDecision(string(decision), standardApprovalDecisions()); !valid {
					return "", "", "", "", nil, adapter.ErrInvalidResolution
				}
				decisions[string(decision)] = true
			}
			if len(decisions) == 0 {
				return "", "", "", "", nil, adapter.ErrInvalidResolution
			}
		}
		return params.ThreadID, params.TurnID, params.ItemID, reason, decisions, nil
	case native.MethodFileApproval:
		var params native.FileApprovalParams
		if decodeErr := json.Unmarshal(raw, &params); decodeErr != nil || params.ThreadID == "" || params.TurnID == "" || params.ItemID == "" {
			return "", "", "", "", nil, adapter.ErrInvalidResolution
		}
		if params.Reason != nil {
			reason = *params.Reason
		}
		return params.ThreadID, params.TurnID, params.ItemID, reason, decisions, nil
	default:
		return "", "", "", "", nil, adapter.ErrInvalidResolution
	}
}

func standardApprovalDecisions() map[string]bool {
	return map[string]bool{"accept": true, "acceptForSession": true, "decline": true, "cancel": true}
}

func permissionChoices(decisions map[string]bool) []protocol.PermissionChoice {
	definitions := []protocol.PermissionChoice{
		{ID: "accept", Label: "Approve once"},
		{ID: "acceptForSession", Label: "Approve for session"},
		{ID: "decline", Label: "Deny"},
		{ID: "cancel", Label: "Deny and cancel run"},
	}
	choices := make([]protocol.PermissionChoice, 0, len(decisions))
	for _, choice := range definitions {
		if decisions[choice.ID] {
			choices = append(choices, choice)
		}
	}
	return choices
}

func (session *session) handleNotification(notification rpc.NotificationMessage) {
	switch notification.Method {
	case "thread/closed":
		session.observeThreadClosed(notification.Params)
		return
	case "error", native.MethodTurnStarted, native.MethodTurnCompleted, native.MethodAgentDelta, native.MethodReasoningDelta, native.MethodItemStarted, native.MethodItemCompleted, native.MethodTokenUsage:
	default:
		return
	}
	session.opMu.Lock()
	defer session.opMu.Unlock()
	switch notification.Method {
	case "error":
		var value native.ErrorNotification
		if json.Unmarshal(notification.Params, &value) == nil && contextOverflow(value.Error.CodexErrorInfo) {
			if run := session.runFor(value.ThreadID, value.TurnID); run != nil && !run.terminal {
				run.overflow = true
			}
		}
	case native.MethodTurnStarted:
		var value native.TurnStartedNotification
		if json.Unmarshal(notification.Params, &value) != nil {
			session.failActive("invalid_native_event", "invalid turn/started payload")
			return
		}
		session.onStarted(value)
	case native.MethodAgentDelta, native.MethodReasoningDelta:
		reasoning := notification.Method == native.MethodReasoningDelta
		var value native.AgentMessageDeltaNotification
		if json.Unmarshal(notification.Params, &value) != nil {
			detail := "invalid agent message delta"
			if reasoning {
				detail = "invalid reasoning summary delta"
			}
			session.failActive("invalid_native_event", detail)
			return
		}
		session.onDelta(value, reasoning)
	case native.MethodItemStarted, native.MethodItemCompleted:
		var value native.ItemNotification
		if json.Unmarshal(notification.Params, &value) != nil {
			session.failActive("invalid_native_event", "invalid item lifecycle payload")
			return
		}
		session.onItem(notification.Method, value)
	case native.MethodTokenUsage:
		var value native.ThreadTokenUsageUpdatedNotification
		if json.Unmarshal(notification.Params, &value) != nil {
			session.failActive("invalid_native_event", "invalid thread/tokenUsage/updated payload")
			return
		}
		session.onTokenUsage(value)
	case native.MethodTurnCompleted:
		var value native.TurnCompletedNotification
		if json.Unmarshal(notification.Params, &value) != nil {
			session.failActive("invalid_native_event", "invalid turn/completed payload")
			return
		}
		session.onCompleted(value)
	}
}

func (session *session) onTokenUsage(value native.ThreadTokenUsageUpdatedNotification) {
	if value.ThreadID != session.threadID {
		return
	}
	total := value.TokenUsage.Total
	session.mu.Lock()
	defer session.mu.Unlock()
	session.threadUsage = total
	run := session.runs[session.turns[value.TurnID]]
	if run == nil || run.terminal {
		return
	}
	input := growth(total.InputTokens, run.usageBase.InputTokens)
	output := growth(total.OutputTokens, run.usageBase.OutputTokens)
	count := growth(total.TotalTokens, run.usageBase.TotalTokens)
	run.usage = &protocol.Usage{InputTokens: &input, OutputTokens: &output, TotalTokens: &count}
}

func growth(now, before int64) uint64 {
	if now <= before {
		return 0
	}
	return uint64(now - before)
}

func (session *session) runFor(threadID, turnID string) *runState {
	if threadID != session.threadID {
		return nil
	}
	session.mu.Lock()
	defer session.mu.Unlock()
	return session.runs[session.turns[turnID]]
}

func (session *session) prepareEvent(run *runState) bool {
	session.mu.Lock()
	defer session.mu.Unlock()
	return !run.terminal
}

func (session *session) onStarted(value native.TurnStartedNotification) {
	if value.ThreadID != session.threadID || value.Turn.ID == "" {
		return
	}
	if pending := session.active; pending != nil && pending.compactAck != nil {
		ack := pending.compactAck
		session.opMu.Unlock()
		<-ack
		session.opMu.Lock()
		if session.active != pending {
			return
		}
	}
	session.mu.Lock()
	run := session.runs[session.turns[value.Turn.ID]]
	if run == nil && session.active != nil && session.active.awaitingCompactTurn() && value.Turn.Status == native.TurnInProgress {
		run = session.active
		run.turnID = value.Turn.ID
		session.turns[run.turnID] = run.id
		session.runs[run.id] = run
		session.state.ActiveRunID = run.id
	}
	if run == nil || run.started || run.terminal {
		session.mu.Unlock()
		return
	}
	run.started = true
	run.status = protocol.RunRunning
	session.state.Status = protocol.SessionRunning
	session.state.UpdatedAtMS = session.clock.Now().UnixMilli()
	session.mu.Unlock()
	_ = session.emit(run, protocol.TypeRunStarted, protocol.RunStartedPayload{SessionID: session.state.SessionID, RunID: run.id, Status: protocol.RunRunning, ModelID: run.model, StartedAtMS: session.clock.Now().UnixMilli()}, false)
	if run.compactStart != nil {
		session.startCompaction(run, protocol.CompactionRequested, "")
		close(run.compactStart)
	}
}

func (session *session) onDelta(value native.AgentMessageDeltaNotification, reasoning bool) {
	run := session.runFor(value.ThreadID, value.TurnID)
	if run == nil || !run.started || run.terminal {
		return
	}
	var part protocol.ContentPart
	if reasoning {
		part = protocol.ContentPart{Type: protocol.ContentReasoning, Reasoning: value.Delta}
	} else {
		session.mu.Lock()
		run.text += value.Delta
		session.mu.Unlock()
		part = protocol.ContentPart{Type: protocol.ContentText, Text: value.Delta}
	}
	_ = session.emit(run, protocol.TypeContentDelta, protocol.ContentDeltaPayload{SessionID: session.state.SessionID, RunID: run.id, MessageID: run.messageID, Part: part}, false)
}

func (session *session) onItem(method string, value native.ItemNotification) {
	run := session.runFor(value.ThreadID, value.TurnID)
	if run == nil || !run.started || run.terminal {
		return
	}
	if value.Item.Type == "contextCompaction" {
		session.compactItemEvent(run, method, value.Item.ID)
		return
	}
	if method == native.MethodItemCompleted && value.Item.Type == "agentMessage" {
		moderation := bytes.TrimSpace(value.Item.Moderation)
		if len(moderation) != 0 && !bytes.Equal(moderation, []byte("null")) {
			session.failRun(run, "unsupported_moderation", "Codex moderation cannot be represented by this adapter")
			return
		}
		text := value.Item.Text
		session.mu.Lock()
		run.finalText = &text
		session.mu.Unlock()
		return
	}
	name := itemName(value.Item)
	if name == "" || value.Item.ID == "" {
		return
	}
	session.mu.Lock()
	binding, exists := session.items[value.Item.ID]
	if method == native.MethodItemStarted {
		if exists || run.terminal {
			session.mu.Unlock()
			return
		}
		binding = itemBinding{runID: run.id, toolCallID: protocol.ToolCallID(session.ids.NewID("tool-call")), name: name, arguments: itemArguments(value.Item), nativeItem: value.Item.Subagent.Raw, started: true, order: session.nextOrder}
		if value.Item.Type == "mcpToolCall" {
			binding.source = session.mcpSource(value.Item.Server, name)
		}
		session.nextOrder++
		session.items[value.Item.ID] = binding
		session.mu.Unlock()
		payload := actionPayload(session.state.SessionID, run.id, binding)
		session.emitAction(run, protocol.TypeActionCallRequested, payload, binding.nativeItem)
		session.emitAction(run, protocol.TypeActionCallStarted, payload, binding.nativeItem)
		return
	}
	if !exists || binding.runID != run.id || binding.terminal {
		session.mu.Unlock()
		session.failRun(run, "invalid_native_action", "item/completed arrived without one active item/started")
		return
	}
	binding.terminal = true
	session.items[value.Item.ID] = binding
	session.mu.Unlock()
	payload := actionTerminalPayload(session.state.SessionID, run.id, binding)
	if value.Item.Type == "collabAgentToolCall" && value.Item.Status == "interrupted" {
		session.emitAction(run, protocol.TypeActionCallCancelled, payload, value.Item.Subagent.Raw)
		return
	}
	if value.Item.Error != nil || value.Item.Status == "failed" {
		message := "native action failed"
		if value.Item.Error != nil && value.Item.Error.Message != "" {
			message = value.Item.Error.Message
		}
		payload.Error = &protocol.ProtocolError{Code: "native_action_failed", Message: message}
		session.emitAction(run, protocol.TypeActionCallFailed, payload, value.Item.Subagent.Raw)
		return
	}
	payload.Result = value.Item.Result
	switch value.Item.Type {
	case "subAgentActivity":
		payload.Result, _ = json.Marshal(itemTextField("kind", value.Item.Subagent.Kind))
	case "collabAgentToolCall":
		payload.Result, _ = json.Marshal(itemTextField("status", value.Item.Status))
	case "commandExecution":
		output := ""
		if value.Item.Output != nil {
			output = *value.Item.Output
		}
		result := map[string]any{
			"output": output, "exitCode": value.Item.ExitCode,
			"command": value.Item.Command, "cwd": value.Item.Cwd,
		}
		if len(value.Item.Result) != 0 {
			result["nativeResult"] = value.Item.Result
		}
		payload.Result, _ = json.Marshal(result)
	default:
		if len(payload.Result) == 0 {
			output := ""
			if value.Item.Output != nil {
				output = *value.Item.Output
			}
			payload.Result, _ = json.Marshal(map[string]string{"output": output})
		}
	}
	session.emitAction(run, protocol.TypeActionCallCompleted, payload, value.Item.Subagent.Raw)
}

func actionPayload(sessionID protocol.SessionID, runID protocol.RunID, binding itemBinding) protocol.ActionCallPayload {
	return protocol.ActionCallPayload{
		SessionID: sessionID, RunID: runID, ToolCallID: binding.toolCallID,
		Name: binding.name, Source: binding.source, ArgumentsJSON: binding.arguments,
		RequestedBy: endpointID, ExecutionOwner: "codex.app-server",
	}
}

func actionTerminalPayload(sessionID protocol.SessionID, runID protocol.RunID, binding itemBinding) protocol.ActionCallPayload {
	return protocol.ActionCallPayload{
		SessionID: sessionID, RunID: runID, ToolCallID: binding.toolCallID,
		Name: binding.name, Source: binding.source, RequestedBy: endpointID, ExecutionOwner: "codex.app-server",
	}
}

func itemArguments(item native.Item) json.RawMessage {
	if len(item.Arguments) != 0 {
		return append(json.RawMessage(nil), item.Arguments...)
	}
	var value any
	switch item.Type {
	case "subAgentActivity":
		value = itemTextField("kind", item.Subagent.Kind)
	case "collabAgentToolCall":
		value = itemTextField("prompt", item.Subagent.Prompt)
	case "commandExecution":
		value = map[string]string{"command": item.Command, "cwd": item.Cwd}
	case "fileChange":
		value = map[string]any{"changes": item.Changes}
	default:
		value = map[string]string{"server": item.Server, "tool": item.Tool}
	}
	encoded, _ := json.Marshal(value)
	return encoded
}

func itemTextField(name, text string) map[string]string {
	if text == "" {
		return map[string]string{}
	}
	return map[string]string{name: text}
}

func itemName(item native.Item) string {
	switch item.Type {
	case "commandExecution":
		return "codex.command"
	case "fileChange":
		return "codex.file_change"
	case "subAgentActivity":
		return "codex.subagent.activity"
	case "collabAgentToolCall":
		if item.Tool != "" {
			return "codex.collab." + item.Tool
		}
		return ""
	case "mcpToolCall":
		if item.Server != "" || item.Tool != "" {
			return mcpToolName(item.Server, item.Tool)
		}
		return "mcp.tool"
	default:
		return ""
	}
}

func (session *session) onCompleted(value native.TurnCompletedNotification) {
	run := session.runFor(value.ThreadID, value.Turn.ID)
	if run == nil || !session.prepareEvent(run) {
		return
	}
	session.selection.completedTurn = true
	snapshot := session.snapshotTurn(run)
	session.settleRun(run, completedTurnOutcome(value.Turn, snapshot))
}

type turnSnapshot struct {
	text      string
	finalText *string
	schema    *validation.OutputSchema
	usage     *protocol.Usage
}

func (session *session) snapshotTurn(run *runState) turnSnapshot {
	session.mu.Lock()
	defer session.mu.Unlock()
	return turnSnapshot{text: run.text, finalText: run.finalText, schema: run.schema, usage: run.usage}
}

type turnOutcome struct {
	status    protocol.RunStatus
	text      string
	result    json.RawMessage
	failure   protocol.ProtocolError
	usage     *protocol.Usage
	settledBy string
}

func completedTurnOutcome(turn native.Turn, snapshot turnSnapshot) turnOutcome {
	switch turn.Status {
	case native.TurnCompleted:
		result, err := structuredResult(snapshot.schema, snapshot.finalText)
		if err != nil {
			return failedTurnOutcome("structured_output_failed", err.Error(), snapshot.usage, "")
		}
		return turnOutcome{status: protocol.RunCompleted, text: snapshot.text, result: result, usage: snapshot.usage}
	case native.TurnInterrupted:
		return turnOutcome{status: protocol.RunCancelled, usage: snapshot.usage}
	case native.TurnFailed:
		message := "native turn failed"
		if turn.Error != nil && turn.Error.Message != "" {
			message = turn.Error.Message
		}
		return failedTurnOutcome("native_turn_failed", message, snapshot.usage, "")
	default:
		return failedTurnOutcome("invalid_native_terminal", "turn/completed did not contain a terminal status", nil, "")
	}
}

func structuredResult(schema *validation.OutputSchema, final *string) (json.RawMessage, error) {
	if schema == nil {
		return nil, nil
	}
	if final == nil {
		return nil, errors.New("the turn completed without a final assistant message to read the structured result from")
	}
	var compact bytes.Buffer
	if err := json.Compact(&compact, []byte(strings.TrimSpace(*final))); err != nil {
		return nil, errors.New("the final assistant message is not JSON")
	}
	if err := schema.Validate(compact.Bytes()); err != nil {
		return nil, errors.New("the final assistant message does not conform to the output_schema")
	}
	return compact.Bytes(), nil
}

func (session *session) closePendingInteractions(run *runState, status protocol.RunStatus) {
	session.mu.Lock()
	type pendingInteraction struct {
		id      protocol.InteractionID
		binding *interactionBinding
	}
	var pending []pendingInteraction
	for id, binding := range session.interactions {
		if binding.runID == run.id && !binding.resolved {
			binding.resolved = true
			pending = append(pending, pendingInteraction{id: id, binding: binding})
		}
	}
	session.mu.Unlock()
	sort.Slice(pending, func(i, j int) bool { return pending[i].binding.order < pending[j].binding.order })
	for _, entry := range pending {
		_ = entry.binding.request.RespondError(context.Background(), -32800, "OXAP run terminated before interaction resolution", nil)
		if entry.binding.kind == permissionInteraction {
			outcome := protocol.InteractionFailed
			if status == protocol.RunCancelled {
				outcome = protocol.InteractionCancelled
			}
			reason := protocol.ProtocolError{Code: "run_terminated", Message: "run terminated before permission resolution"}
			_ = session.emit(run, protocol.TypeActionPermissionResolved, protocol.PermissionResolvedPayload{InteractionID: entry.id, RequestedBy: entry.binding.requestedBy, RespondedBy: entry.binding.respondedBy, SessionID: session.state.SessionID, RunID: run.id, ToolCallID: entry.binding.toolCallID, Outcome: outcome, Reason: &reason}, false)
		} else {
			_ = session.emit(run, protocol.TypeUserInputResolved, protocol.UserInputResolvedPayload{InteractionID: entry.id, RequestedBy: entry.binding.requestedBy, RespondedBy: entry.binding.respondedBy, SessionID: session.state.SessionID, RunID: run.id, Status: protocol.InputCancelled}, false)
		}
	}
}

func (session *session) closePendingActions(run *runState, status protocol.RunStatus) {
	session.mu.Lock()
	var pending []itemBinding
	for id, binding := range session.items {
		if binding.runID == run.id && binding.started && !binding.terminal {
			binding.terminal = true
			session.items[id] = binding
			pending = append(pending, binding)
		}
	}
	session.mu.Unlock()
	sort.Slice(pending, func(i, j int) bool { return pending[i].order < pending[j].order })
	for _, binding := range pending {
		payload := actionTerminalPayload(session.state.SessionID, run.id, binding)
		if status == protocol.RunCancelled {
			session.emitAction(run, protocol.TypeActionCallCancelled, payload, binding.nativeItem)
			continue
		}
		payload.Error = &protocol.ProtocolError{Code: "native_action_incomplete", Message: "native turn ended before the action completed"}
		session.emitAction(run, protocol.TypeActionCallFailed, payload, binding.nativeItem)
	}
}

func (session *session) failActive(code, message string) {
	session.failActiveSettled(code, message, "")
}

func (session *session) failActiveSettled(code, message, settledBy string) {
	session.mu.Lock()
	run := session.active
	session.mu.Unlock()
	if run != nil && !run.awaitingCompactTurn() {
		session.failRunSettled(run, code, message, settledBy)
	}
}

func (session *session) failRun(run *runState, code, message string) {
	session.failRunSettled(run, code, message, "")
}

func (session *session) failRunSettled(run *runState, code, message, settledBy string) {
	session.settleRun(run, failedTurnOutcome(code, message, nil, settledBy))
}

func failedTurnOutcome(code, message string, usage *protocol.Usage, settledBy string) turnOutcome {
	if message == "" {
		message = code
	}
	return turnOutcome{status: protocol.RunFailed, failure: protocol.ProtocolError{Code: code, Message: message}, usage: usage, settledBy: settledBy}
}

func (session *session) settleRun(run *runState, outcome turnOutcome) {
	session.closePendingInteractions(run, outcome.status)
	session.closePendingActions(run, outcome.status)
	if run.compaction != "" {
		if outcome.status == protocol.RunCompleted {
			outcome = failedTurnOutcome("incomplete_compaction", "Codex did not complete the compaction item", outcome.usage, "")
		}
		if outcome.status == protocol.RunCancelled {
			session.endCompaction(run, protocol.CompactionCancelled, nil)
		} else {
			session.endCompaction(run, protocol.CompactionFailed, &outcome.failure)
		}
	}
	sessionID := session.state.SessionID
	switch outcome.status {
	case protocol.RunCompleted:
		stop := "end_turn"
		if run.compactStart != nil {
			stop = "compacted"
		}
		_ = session.emit(run, protocol.TypeRunCompleted, protocol.RunCompletedPayload{
			SessionID: sessionID, RunID: run.id, StopReason: stop, Usage: outcome.usage, Result: outcome.result,
			FinalResponse: protocol.Message{ID: run.messageID, Role: protocol.RoleAssistant, Content: protocol.TextContent(outcome.text)},
		}, true)
	case protocol.RunCancelled:
		_ = session.emit(run, protocol.TypeRunCancelled, protocol.RunCancelledPayload{
			SessionID: sessionID, RunID: run.id, Reason: "native turn interrupted", Usage: outcome.usage,
		}, true)
	case protocol.RunFailed:
		_ = session.emit(run, protocol.TypeRunFailed, protocol.RunFailedPayload{
			SessionID: sessionID, RunID: run.id, Error: outcome.failure, Usage: outcome.usage, SettledBy: outcome.settledBy,
		}, true)
	}
}

func errorString(err error) string {
	if err == nil {
		return "Codex app-server transport closed before terminal settlement"
	}
	return err.Error()
}

func cloneEnvelope(envelope protocol.Envelope) protocol.Envelope {
	cloned := envelope
	if envelope.Payload != nil {
		cloned.Payload = append(json.RawMessage(nil), envelope.Payload...)
	}
	if envelope.Sequence != nil {
		sequence := *envelope.Sequence
		cloned.Sequence = &sequence
	}
	if envelope.TimestampMS != nil {
		timestamp := *envelope.TimestampMS
		cloned.TimestampMS = &timestamp
	}
	if envelope.Extensions != nil {
		cloned.Extensions = make(map[string]json.RawMessage, len(envelope.Extensions))
		for key, value := range envelope.Extensions {
			cloned.Extensions[key] = append(json.RawMessage(nil), value...)
		}
	}
	return cloned
}

func (session *session) emit(run *runState, typ protocol.EnvelopeType, payload any, terminal bool) error {
	return session.emitWithExtensions(run, typ, payload, terminal, nil)
}

func (session *session) emitAction(run *runState, typ protocol.EnvelopeType, payload protocol.ActionCallPayload, item json.RawMessage) {
	var extensions map[string]json.RawMessage
	if item != nil {
		extensions = map[string]json.RawMessage{"com.openai.codex.item": item}
	}
	_ = session.emitWithExtensions(run, typ, payload, false, extensions)
}

func (session *session) emitWithExtensions(run *runState, typ protocol.EnvelopeType, payload any, terminal bool, extensions map[string]json.RawMessage) error {
	session.emitMu.Lock()
	defer session.emitMu.Unlock()
	session.mu.Lock()
	if run.terminal {
		session.mu.Unlock()
		return errors.New("codex app-server adapter: run is terminal")
	}
	sequence := run.nextSequence
	run.nextSequence++
	session.mu.Unlock()
	envelope, err := protocol.NewEnvelope(typ, protocol.EnvelopeID(session.ids.NewID("event")), payload)
	if err != nil {
		return err
	}
	now := session.clock.Now().UnixMilli()
	envelope.SessionID = session.state.SessionID
	envelope.RunID = run.id
	if toolPayload, ok := payload.(protocol.ActionCallPayload); ok {
		envelope.ToolCallID = toolPayload.ToolCallID
	}
	switch interactionPayload := payload.(type) {
	case protocol.PermissionRequestedPayload:
		envelope.ToolCallID = interactionPayload.ToolCallID
	case protocol.PermissionResolvedPayload:
		envelope.ToolCallID = interactionPayload.ToolCallID
	}
	envelope.Sequence = &sequence
	envelope.TimestampMS = &now
	envelope.CapabilityRevision = session.revision
	envelope.Extensions = extensions

	session.mu.Lock()
	session.journal = append(session.journal, envelope)
	if len(session.journal) > session.capacity {
		session.journal = append([]protocol.Envelope(nil), session.journal[len(session.journal)-session.capacity:]...)
	}
	subscribers := append([]*subscriber(nil), run.subscribers...)
	if terminal {
		run.terminal = true
		run.status = terminalStatus(typ)
		session.state.Status = protocol.SessionIdle
		session.state.ActiveRunID = ""
		session.state.TranscriptCursor = strconv.FormatUint(sequence, 10)
		session.state.UpdatedAtMS = now
		if session.active == run {
			session.active = nil
		}
		run.subscribers = nil
	}
	session.mu.Unlock()
	for _, subscriber := range subscribers {
		if subscriber.detached {
			continue
		}
		if len(subscriber.stream) < cap(subscriber.stream)-1 {
			subscriber.stream <- adapter.Result{Envelope: cloneEnvelope(envelope)}
			if terminal {
				subscriber.detached = true
				close(subscriber.stream)
			}
			continue
		}

		subscriber.stream <- adapter.Result{Error: adapter.ErrEventStreamOverflow}
		subscriber.detached = true
		close(subscriber.stream)
	}
	return nil
}

func terminalStatus(typ protocol.EnvelopeType) protocol.RunStatus {
	switch typ {
	case protocol.TypeRunCompleted:
		return protocol.RunCompleted
	case protocol.TypeRunCancelled:
		return protocol.RunCancelled
	default:
		return protocol.RunFailed
	}
}

var _ adapter.Session = (*session)(nil)

func (session *session) NativeSessionID() string {
	return session.threadID
}
