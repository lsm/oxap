package conformance

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"strings"
	"time"

	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/validation"
)

type Check struct {
	Name   string `json:"name"`
	Passed bool   `json:"passed"`
	Detail string `json:"detail,omitempty"`

	Skipped bool `json:"skipped,omitempty"`
}

type Report struct {
	Checks      []Check                 `json:"checks"`
	Diagnostics []validation.Diagnostic `json:"diagnostics,omitempty"`
	Trace       []protocol.Envelope     `json:"-"`
	Passed      bool                    `json:"passed"`
}

type Options struct {
	Command   []string
	SessionID protocol.SessionID
	Stderr    io.Writer

	LineDeadline time.Duration

	Model string
}

type runner struct {
	client   *Client
	report   *Report
	session  protocol.SessionID
	revision string
	runID    protocol.RunID
	ids      int

	descriptor protocol.CapabilityDescriptor

	model string
}

func (r *runner) next(kind string) protocol.EnvelopeID {
	r.ids++
	return protocol.EnvelopeID(fmt.Sprintf("conformance-%s-%d", kind, r.ids))
}

func (r *runner) pass(name string) {
	r.report.Checks = append(r.report.Checks, Check{Name: name, Passed: true})
}
func (r *runner) fail(name, detail string) {

	if closed := r.client.ClosedByRunner(); closed != nil && strings.Contains(detail, "file already closed") {
		detail = "not exercised: this runner closed the endpoint after an earlier check timed out (" + closed.Error() + ")"
	}
	r.report.Checks = append(r.report.Checks, Check{Name: name, Detail: detail})
}

func (r *runner) skip(name, detail string) {
	r.report.Checks = append(r.report.Checks, Check{Name: name, Passed: true, Skipped: true, Detail: detail})
}

func (r *runner) record(name string, err error) bool {
	if err != nil {
		r.fail(name, err.Error())
		return false
	}
	r.pass(name)
	return true
}

func (r *runner) request(typ protocol.EnvelopeType, payload any, runID protocol.RunID, revision string) (protocol.Envelope, error) {
	envelope, err := protocol.NewEnvelope(typ, r.next("request"), payload)
	if err != nil {
		return protocol.Envelope{}, err
	}
	envelope.SessionID = r.session
	envelope.RunID = runID
	envelope.CapabilityRevision = revision
	if err := r.client.Send(envelope); err != nil {
		return protocol.Envelope{}, err
	}
	answer, err := r.client.Response(envelope.ID)
	if err != nil {
		return protocol.Envelope{}, err
	}
	if answer.Type == protocol.TypeErrorResponse {
		var failure protocol.ErrorResponse
		_ = answer.DecodePayload(&failure)
		return answer, fmt.Errorf("%s was refused %s: %s", typ, failure.Error.Code, failure.Error.Message)
	}
	return answer, nil
}

func Run(ctx context.Context, options Options) (*Report, error) {
	if len(options.Command) == 0 {
		return nil, fmt.Errorf("conformance: a command to run is required")
	}
	session := options.SessionID
	if session == "" {
		session = "conformance"
	}
	client, err := SpawnWithDeadline(ctx, options.Command[0], options.Command[1:], options.Stderr, options.LineDeadline)
	if err != nil {
		return nil, err
	}
	defer client.Close()
	r := &runner{client: client, report: &Report{}, session: session, model: options.Model}

	r.drive()

	if err := client.CloseInput(); err != nil {
		r.fail("stdin close is accepted", err.Error())
	}
	code, waitErr := client.Wait()
	switch {
	case waitErr != nil:
		r.fail("endpoint exits after stdin EOF", waitErr.Error())
	case code != 0:
		r.fail("endpoint exits 0 after stdin EOF", fmt.Sprintf("exit code %d", code))
	default:
		r.pass("endpoint exits 0 after stdin EOF")
	}

	r.report.Trace = client.Transcript()
	r.validate()
	r.report.Checks = append(r.report.Checks, framingContract(ctx, options))
	r.report.Checks = append(r.report.Checks, unaddressableContract(ctx, options))

	r.report.Passed = true
	for _, check := range r.report.Checks {
		if !check.Passed {
			r.report.Passed = false
		}
	}
	return r.report, nil
}

func (r *runner) drive() {

	if initialized, err := r.request(protocol.TypeProtocolInitializeRequest, protocol.InitializeRequest{
		Participant:      &protocol.Participant{ID: "conformance", Name: "OXAP conformance runner"},
		ProtocolVersions: []string{protocol.Version},
		Profiles:         []string{protocol.Profile},
	}, "", ""); err != nil {
		r.fail("protocol.initialize.request is answered", err.Error())
	} else {
		var answer protocol.InitializeResponse
		if err := initialized.DecodePayload(&answer); err != nil {
			r.fail("protocol.initialize.response decodes", err.Error())
		} else {
			r.pass("protocol.initialize.request is answered")
		}
	}

	capabilities, err := r.request(protocol.TypeCapabilitiesRequest, protocol.CapabilitiesRequest{}, "", "")
	if !r.record("capabilities.request is answered", err) {
		return
	}
	if err := capabilities.DecodePayload(&r.descriptor); err != nil {
		r.fail("capabilities.response decodes as a descriptor", err.Error())
		return
	}
	r.revision = capabilities.CapabilityRevision
	if r.revision == "" {
		r.fail("capabilities.response carries a capability revision", "the response set no capability_revision, so nothing can be bound to this descriptor")
	} else {
		r.pass("capabilities.response carries a capability revision")
	}
	if support, ok := r.descriptor.Features[protocol.FeatureSessionModelSwitch]; !ok || support.Level == "" || support.Level == protocol.SupportUnavailable {
		r.fail("core session.model.switch is advertised", "the endpoint did not advertise the core model switch capability")
	} else {
		r.pass("core session.model.switch is advertised")
	}

	opened, err := r.request(protocol.TypeSessionOpenRequest, protocol.SessionOpenRequest{SessionID: r.session}, "", r.revision)
	if !r.record("session.open.request is answered", err) {
		return
	}
	var state protocol.SessionState
	if err := opened.DecodePayload(&state); err != nil {
		r.fail("session.open.response decodes as a session state", err.Error())
		return
	}
	if state.SessionID != r.session {
		r.fail("the open names the session it was asked for", fmt.Sprintf("opened %q, asked for %q", state.SessionID, r.session))
	} else {
		r.pass("the open names the session it was asked for")
	}
	r.exerciseSessionList()
	selected := r.electModel(state.CurrentModelID)
	if selected == "" {
		selected = state.CurrentModelID
	}
	switched := r.exerciseModelSwitch(selected, state.CurrentModelID)

	submission := protocol.MessageSubmitRequest{
		SessionID: r.session,
		Delivery:  protocol.DeliveryAuto,
		Messages:  []protocol.Message{{Role: protocol.RoleUser, Content: protocol.TextContent("drive one scripted run")}},
	}
	if !switched && selected != "" {
		submission.ModelID = protocol.ControlValue(selected)
	}
	admitted, err := r.request(protocol.TypeSessionMessageSubmitRequest, submission, "", r.revision)
	if !r.record("session.message.submit.request is answered", err) {
		return
	}
	var admission protocol.MessageSubmitResponse
	if err := admitted.DecodePayload(&admission); err != nil {
		r.fail("the admission decodes", err.Error())
		return
	}
	if !admission.Accepted || admission.RunID == "" {
		r.fail("the submission is admitted and names its run", fmt.Sprintf("accepted=%v run=%q", admission.Accepted, admission.RunID))
		return
	}
	r.pass("the submission is admitted and names its run")
	r.runID = admission.RunID
	if switched {
		if admission.ModelID != selected {
			r.fail("the switched model is used by the next run", fmt.Sprintf("admission used %q, want %q", admission.ModelID, selected))
		} else {
			r.pass("the switched model is used by the next run")
		}
	}

	const delivery = "the admission repeats requested_delivery and reports a concrete effective_delivery"
	switch {
	case admission.RequestedDelivery != protocol.DeliveryAuto:
		r.fail(delivery, fmt.Sprintf("requested_delivery came back %q, want %q", admission.RequestedDelivery, protocol.DeliveryAuto))
	case admission.EffectiveDelivery == "" || string(admission.EffectiveDelivery) == string(protocol.DeliveryAuto):
		r.fail(delivery, fmt.Sprintf("effective_delivery is %q; auto must resolve to a concrete mode", admission.EffectiveDelivery))
	default:
		r.pass(delivery)
	}

	r.consumeRun()

	r.replayRun()

	if _, err := r.request(protocol.TypeSessionStateRequest, protocol.SessionStateRequest{SessionID: r.session}, "", r.revision); err != nil {
		r.fail("session.state.request is answered after the run settles", err.Error())
	} else {
		r.pass("session.state.request is answered after the run settles")
	}

	r.refuseStaleRevision()
	r.answerCancel()
	r.refuseAddressableEnvelope()
	r.refuseRetiredRequest()
	r.refuseUnknownReopen()
}

func (r *runner) refuseUnknownReopen() {
	const name = "a reopen of a session the endpoint never had is refused, not answered with a fresh session"
	never := r.session + "-never-opened"
	request := protocol.SessionOpenRequest{SessionID: never, Reopen: true}
	if support := r.descriptor.Features[protocol.FeatureOpenReopen]; support.Level == protocol.SupportDegraded {
		request.AllowDegradedFeatures = []string{protocol.FeatureOpenReopen}
	}
	envelope, err := protocol.NewEnvelope(protocol.TypeSessionOpenRequest, r.next("request"), request)
	if err != nil {
		r.fail(name, err.Error())
		return
	}
	envelope.SessionID = protocol.SessionID(never)
	envelope.CapabilityRevision = r.revision
	if err := r.client.Probe(envelope); err != nil {
		r.fail(name, err.Error())
		return
	}
	answer, err := r.client.Response(envelope.ID)
	if err != nil {
		r.fail(name, err.Error())
		return
	}
	if answer.Type != protocol.TypeErrorResponse {
		r.fail(name, fmt.Sprintf("a reopen naming %q was answered %s", never, answer.Type))
		return
	}
	var failure protocol.ErrorResponse
	if err := answer.DecodePayload(&failure); err != nil {
		r.fail(name, err.Error())
		return
	}
	support, advertised := r.descriptor.Features[protocol.FeatureOpenReopen]
	if advertised && support.Level != "" && support.Level != protocol.SupportUnavailable {
		if failure.Error.Code != "unknown_session" {
			r.fail(name, fmt.Sprintf("an endpoint advertising %s refused %q, want %q", protocol.FeatureOpenReopen, failure.Error.Code, "unknown_session"))
			return
		}
		r.pass(name)
		return
	}
	if feature, _ := failure.Error.Details["feature"].(string); failure.Error.Code != "unsupported_feature" || feature != protocol.FeatureOpenReopen {
		r.fail(name, fmt.Sprintf("an endpoint not advertising %s refused %q naming %q, want unsupported_feature naming the key", protocol.FeatureOpenReopen, failure.Error.Code, feature))
		return
	}
	r.pass(name)
}

func (r *runner) exerciseModelSwitch(model, previous string) bool {
	const name = "session.model.switch changes the session default"
	if model == "" {
		r.fail(name, "no model is named by --model, the session state, or a model catalog")
		return false
	}
	answer, err := r.request(protocol.TypeSessionModelSwitchRequest, protocol.SessionModelSwitchRequest{
		SessionID: r.session, ModelID: model,
	}, "", r.revision)
	if err != nil {
		r.fail(name, err.Error())
		return false
	}
	if answer.Type != protocol.TypeSessionModelSwitchResponse {
		r.fail(name, fmt.Sprintf("answer type is %q", answer.Type))
		return false
	}
	var switched protocol.SessionModelSwitchResponse
	if err := answer.DecodePayload(&switched); err != nil {
		r.fail(name, err.Error())
		return false
	}
	if switched.SessionID != r.session || switched.ModelID != model || switched.PreviousModelID != previous {
		r.fail(name, fmt.Sprintf("response session=%q model=%q previous=%q", switched.SessionID, switched.ModelID, switched.PreviousModelID))
		return false
	}
	if model != previous {
		updated, err := r.client.Event()
		if err != nil {
			r.fail("session.model.switch publishes canonical state", err.Error())
			return false
		}
		var state protocol.SessionState
		if updated.Type != protocol.TypeSessionStateUpdated || updated.DecodePayload(&state) != nil || state.SessionID != r.session || state.CurrentModelID != model {
			r.fail("session.model.switch publishes canonical state", fmt.Sprintf("event type=%q session=%q model=%q", updated.Type, state.SessionID, state.CurrentModelID))
			return false
		}
		r.pass("session.model.switch publishes canonical state")
	}
	stateAnswer, err := r.request(protocol.TypeSessionStateRequest, protocol.SessionStateRequest{SessionID: r.session}, "", r.revision)
	if err != nil {
		r.fail(name, err.Error())
		return false
	}
	var state protocol.SessionState
	if err := stateAnswer.DecodePayload(&state); err != nil || state.CurrentModelID != model {
		r.fail(name, fmt.Sprintf("state after switch has model %q, want %q: %v", state.CurrentModelID, model, err))
		return false
	}
	r.pass(name)

	const missingName = "session.model.switch refuses a missing model with its id"
	missing := "conformance-no-such-model-" + string(r.next("missing"))
	refusal, _ := r.request(protocol.TypeSessionModelSwitchRequest, protocol.SessionModelSwitchRequest{
		SessionID: r.session, ModelID: missing,
	}, "", r.revision)
	var failure protocol.ErrorResponse
	if refusal.Type != protocol.TypeErrorResponse || refusal.DecodePayload(&failure) != nil ||
		failure.Error.Code != "model_not_found" || failure.Error.Details["model_id"] != missing {
		r.fail(missingName, fmt.Sprintf("answer type=%q code=%q details=%v", refusal.Type, failure.Error.Code, failure.Error.Details))
	} else {
		r.pass(missingName)
	}
	return true
}

func (r *runner) refuseAddressableEnvelope() {
	const name = "an addressable envelope that is wrong draws a correlated refusal"
	envelope, err := protocol.NewEnvelope(protocol.TypeSessionStateRequest, r.next("request"), protocol.SessionStateRequest{SessionID: r.session})
	if err != nil {
		r.fail(name, err.Error())
		return
	}

	envelope.Type = "conformance.not.a.real.request"
	envelope.SessionID = r.session
	envelope.CapabilityRevision = r.revision
	if err := r.client.Probe(envelope); err != nil {
		r.fail(name, err.Error())
		return
	}
	answer, err := r.client.Response(envelope.ID)
	if err != nil {
		r.fail(name, err.Error())
		return
	}
	if answer.Type != protocol.TypeErrorResponse {
		r.fail(name, fmt.Sprintf("an unserveable request was answered %s", answer.Type))
		return
	}
	if answer.InReplyTo != envelope.ID {
		r.fail(name, fmt.Sprintf("the refusal is correlated to %q, not to the request %q that drew it", answer.InReplyTo, envelope.ID))
		return
	}

	if _, err := r.request(protocol.TypeSessionStateRequest, protocol.SessionStateRequest{SessionID: r.session}, "", r.revision); err != nil {
		r.fail(name, "the endpoint stopped answering after a recoverable protocol error: "+err.Error())
		return
	}
	r.pass(name)
}

func (r *runner) refuseRetiredRequest() {
	const name = "a retired 0.1 request is refused with unsupported_version in the current envelope"
	envelope, err := protocol.NewEnvelope(protocol.TypeCapabilitiesRequest, r.next("request"), protocol.CapabilitiesRequest{})
	if err != nil {
		r.fail(name, err.Error())
		return
	}
	envelope.Protocol = protocol.RetiredProtocol
	envelope.Version = protocol.RetiredVersion
	envelope.Profile = protocol.RetiredProtocol + ".agent-control-core"
	if err := r.client.Probe(envelope); err != nil {
		r.fail(name, err.Error())
		return
	}
	answer, err := r.client.Response(envelope.ID)
	if err != nil {
		r.fail(name, err.Error())
		return
	}
	var failure protocol.ErrorResponse
	switch {
	case answer.Type != protocol.TypeErrorResponse:
		r.fail(name, fmt.Sprintf("a retired request was answered %s", answer.Type))
	case answer.Protocol != protocol.Protocol || answer.Version != protocol.Version:
		r.fail(name, fmt.Sprintf("the refusal is %s %s, want %s %s", answer.Protocol, answer.Version, protocol.Protocol, protocol.Version))
	case answer.DecodePayload(&failure) != nil || failure.Error.Code != "unsupported_version":
		r.fail(name, fmt.Sprintf("refused %q, want %q", failure.Error.Code, "unsupported_version"))
	default:
		r.pass(name)
	}
}

func (r *runner) refuseStaleRevision() {
	const name = "a stale capability_revision is refused with stale_capabilities"
	if r.revision == "" {
		r.skip(name, "the endpoint issued no revision, so none can be stale")
		return
	}
	envelope, err := protocol.NewEnvelope(protocol.TypeSessionStateRequest, r.next("request"), protocol.SessionStateRequest{SessionID: r.session})
	if err != nil {
		r.fail(name, err.Error())
		return
	}
	envelope.SessionID = r.session
	envelope.CapabilityRevision = r.revision + "-stale"
	if err := r.client.Probe(envelope); err != nil {
		r.fail(name, err.Error())
		return
	}
	answer, err := r.client.Response(envelope.ID)
	if err != nil {
		r.fail(name, err.Error())
		return
	}
	if answer.Type != protocol.TypeErrorResponse {
		r.fail(name, fmt.Sprintf("a request citing a revision this endpoint never issued was answered %s", answer.Type))
		return
	}
	var failure protocol.ErrorResponse
	if err := answer.DecodePayload(&failure); err != nil {
		r.fail(name, err.Error())
		return
	}
	if failure.Error.Code != "stale_capabilities" {
		r.fail(name, fmt.Sprintf("refused %q, want %q", failure.Error.Code, "stale_capabilities"))
		return
	}
	r.pass(name)
}

func (r *runner) answerCancel() {
	const name = "run.cancel.request is supported, or refused as unavailable"
	if r.runID == "" {
		r.skip(name, "no run was admitted, so there is nothing to cancel")
		return
	}
	declared := r.descriptor.Features["run.cancel"]
	envelope, err := protocol.NewEnvelope(protocol.TypeRunCancelRequest, r.next("request"), protocol.RunCancelRequest{
		SessionID: r.session, RunID: r.runID,
	})
	if err != nil {
		r.fail(name, err.Error())
		return
	}
	envelope.SessionID = r.session
	envelope.RunID = r.runID
	envelope.CapabilityRevision = r.revision
	if err := r.client.Probe(envelope); err != nil {
		r.fail(name, err.Error())
		return
	}
	answer, err := r.client.Response(envelope.ID)
	if err != nil {
		r.fail(name, err.Error())
		return
	}
	unavailable := declared.Level == "" || declared.Level == protocol.SupportUnavailable
	if !unavailable {
		if answer.Type != protocol.TypeRunCancelResponse && answer.Type != protocol.TypeErrorResponse {
			r.fail(name, fmt.Sprintf("an endpoint declaring run.cancel %q answered %s", declared.Level, answer.Type))
			return
		}
		r.pass(name)
		return
	}
	if answer.Type != protocol.TypeErrorResponse {
		r.fail(name, "an endpoint declaring cancellation unavailable answered the call instead of refusing it")
		return
	}
	var failure protocol.ErrorResponse
	if err := answer.DecodePayload(&failure); err != nil {
		r.fail(name, err.Error())
		return
	}
	if failure.Error.Code != "unsupported_feature" {
		r.fail(name, fmt.Sprintf("refused %q, want the typed %q", failure.Error.Code, "unsupported_feature"))
		return
	}
	r.pass(name)
}

func (r *runner) exerciseSessionList() {
	const name = "session.list is answered with the open session when advertised, or refused as unadvertised"
	envelope, err := protocol.NewEnvelope(protocol.TypeSessionListRequest, r.next("request"), protocol.SessionListRequest{})
	if err != nil {
		r.fail(name, err.Error())
		return
	}
	envelope.CapabilityRevision = r.revision
	if err := r.client.Probe(envelope); err != nil {
		r.fail(name, err.Error())
		return
	}
	answer, err := r.client.Response(envelope.ID)
	if err != nil {
		r.fail(name, err.Error())
		return
	}
	declared := r.descriptor.Features[protocol.FeatureSessionList]
	if declared.Level == "" || declared.Level == protocol.SupportUnavailable {
		var failure protocol.ErrorResponse
		if answer.Type != protocol.TypeErrorResponse || answer.DecodePayload(&failure) != nil || failure.Error.Code != "unsupported_feature" {
			r.fail(name, fmt.Sprintf("an endpoint that does not advertise session.list answered %s", answer.Type))
			return
		}
		r.pass(name)
		return
	}
	var page protocol.SessionListResponse
	if answer.Type != protocol.TypeSessionListResponse || answer.DecodePayload(&page) != nil {
		r.fail(name, fmt.Sprintf("an endpoint advertising session.list %q answered %s", declared.Level, answer.Type))
		return
	}
	for _, entry := range page.Sessions {
		if entry.SessionID == r.session && entry.State == protocol.SessionListLive {
			r.pass(name)
			return
		}
	}
	r.fail(name, fmt.Sprintf("the list does not name the open session %q as live", r.session))
}

func (r *runner) electModel(current string) string {
	if r.model != "" {
		return r.model
	}
	if support, ok := r.descriptor.Features[protocol.FeatureModelsList]; !ok || support.Level == "" || support.Level == protocol.SupportUnavailable {
		return ""
	}
	answer, err := r.request(protocol.TypeModelsRequest, protocol.ModelsRequest{SessionID: r.session}, "", r.revision)
	if err != nil {
		return ""
	}
	var catalog protocol.ModelsResponse
	if err := answer.DecodePayload(&catalog); err != nil || len(catalog.Models) == 0 {
		return ""
	}
	for _, model := range catalog.Models {
		if model.ID != current {
			return model.ID
		}
	}
	for _, model := range catalog.Models {
		if model.Default {
			return model.ID
		}
	}
	return catalog.Models[0].ID
}

func (r *runner) consumeRun() {
	var lastSequence uint64
	for {
		event, err := r.client.Event()
		if err != nil {
			r.fail("the run reaches a terminal event", err.Error())
			return
		}

		if event.Sequence != nil && event.RunID == r.runID {
			if *event.Sequence <= lastSequence {
				r.fail("run events carry an advancing per-run sequence",
					fmt.Sprintf("sequence %d did not advance past %d", *event.Sequence, lastSequence))
				return
			}
			lastSequence = *event.Sequence
		}
		switch event.Type {
		case protocol.TypeActionPermissionRequested:
			if err := r.answerPermission(event); err != nil {
				r.fail("a permission gate is resolvable from the stream", err.Error())
				return
			}
			r.pass("a permission gate is resolvable from the stream")
		case protocol.TypeUserInputRequested:
			if err := r.answerInput(event); err != nil {
				r.fail("a user input gate is resolvable from the stream", err.Error())
				return
			}
			r.pass("a user input gate is resolvable from the stream")
		case protocol.TypeRunCompleted, protocol.TypeRunFailed, protocol.TypeRunCancelled:

			r.report.Checks = append(r.report.Checks, Check{
				Name: "the run reaches a terminal event", Passed: true,
				Detail: "settled " + string(event.Type),
			})
			return
		}
	}
}

func (r *runner) answerPermission(event protocol.Envelope) error {
	var gate protocol.PermissionRequestedPayload
	if err := event.DecodePayload(&gate); err != nil {
		return err
	}
	if len(gate.Choices) == 0 {
		return fmt.Errorf("the permission gate offers no choices, so it cannot be answered")
	}
	_, err := r.request(protocol.TypeActionPermissionResolveRequest, protocol.PermissionResolveRequest{
		InteractionID: gate.InteractionID, RequestedBy: gate.RequestedBy, RespondedBy: gate.RespondedBy,
		SessionID: gate.SessionID, RunID: gate.RunID, ChoiceID: gate.Choices[0].ID, Granted: true,
	}, gate.RunID, r.revision)
	return err
}

func (r *runner) answerInput(event protocol.Envelope) error {
	var gate protocol.UserInputRequestedPayload
	if err := event.DecodePayload(&gate); err != nil {
		return err
	}
	answers := make([]protocol.InputAnswer, 0, len(gate.Questions))
	for _, question := range gate.Questions {
		answer := protocol.InputAnswer{QuestionID: question.ID}
		if len(question.Options) > 0 {
			answer.SelectedOptionIDs = []string{question.Options[0].ID}
		} else {
			answer.Text = "conformance"
		}
		answers = append(answers, answer)
	}
	_, err := r.request(protocol.TypeUserInputResolveRequest, protocol.UserInputResolveRequest{
		InteractionID: gate.InteractionID, RequestedBy: gate.RequestedBy, RespondedBy: gate.RespondedBy,
		SessionID: gate.SessionID, RunID: gate.RunID, Answers: answers,
	}, gate.RunID, r.revision)
	return err
}

func (r *runner) validate() {
	trace, err := json.Marshal(r.report.Trace)
	if err != nil {
		r.fail("the exchange validates as an OXAP trace", err.Error())
		return
	}
	result := validation.MustNew().Validate(bytes.NewReader(trace), "endpoint-conformance")
	r.report.Diagnostics = result.Diagnostics
	if result.Valid() {
		r.pass("the exchange validates as an OXAP trace")
		return
	}
	r.fail("the exchange validates as an OXAP trace", fmt.Sprintf("%d diagnostic(s)", len(result.Diagnostics)))
}

func framingContract(ctx context.Context, options Options) Check {
	return fatalLineContract(ctx, options,
		"a malformed line ends the endpoint non-zero",
		"this is not an envelope",
		"the endpoint exited 0 after a line that is not an OXAP envelope")
}

func unaddressableContract(ctx context.Context, options Options) Check {
	line := `{"protocol":"` + protocol.Protocol + `","version":"` + protocol.Version + `",` +
		`"profile":"` + protocol.Profile + `","type":"capabilities.request"}`
	return fatalLineContract(ctx, options,
		"an envelope with no id ends the endpoint non-zero",
		line,
		"the endpoint exited 0 after an envelope no response could be addressed to")
}

func fatalLineContract(ctx context.Context, options Options, name, line, zeroExit string) Check {
	client, err := SpawnWithDeadline(ctx, options.Command[0], options.Command[1:], io.Discard, options.LineDeadline)
	if err != nil {
		return Check{Name: name, Detail: err.Error()}
	}
	defer client.Close()

	_, _ = client.stdin.Write([]byte(line + "\n"))
	_ = client.CloseInput()
	code, waitErr := client.Wait()
	switch {
	case waitErr != nil:
		return Check{Name: name, Detail: waitErr.Error()}
	case code == 0:
		return Check{Name: name, Detail: zeroExit}
	}
	return Check{Name: name, Passed: true}
}

func (r *runner) replayRun() {
	const accepted = "a cursor replay is accepted and re-delivers the run"
	if r.runID == "" {
		return
	}
	original := runEventSignature(r.client.Transcript(), r.runID)
	from := uint64(0)
	frame := ControlFrame{Control: "replay", ID: "conformance-replay-1", SessionID: r.session, RunID: r.runID, After: &from}
	if err := r.client.SendControl(frame); err != nil {
		r.fail(accepted, err.Error())
		return
	}
	answer, err := r.client.Control(frame.ID)
	if errors.Is(err, ErrControlUnanswered) {

		r.fail(accepted, "the endpoint answered nothing; a control it does not implement must still be answered with unsupported_control")
		return
	}
	if err != nil {
		r.fail(accepted, err.Error())
		return
	}
	switch answer.Control {
	case "replay.accepted":
	case "replay.gap":
		r.fail(accepted, fmt.Sprintf("the endpoint retains nothing at %d; its window is %d..%d",
			answer.RequestedAfter, answer.OldestAvailable, answer.LatestAvailable))
		return
	default:
		if answer.Code == "unsupported_control" {

			r.skip(accepted, "the endpoint does not implement the replay control, which the binding permits")
			return
		}
		r.fail(accepted, fmt.Sprintf("%s: %s", answer.Code, answer.Message))
		return
	}

	var replayed []runEvent
	for {
		event, err := r.client.Event()
		if err != nil {
			r.fail(accepted, err.Error())
			return
		}
		if event.RunID != r.runID || event.Sequence == nil {
			continue
		}
		replayed = append(replayed, runEvent{id: event.ID, typ: event.Type, sequence: *event.Sequence})
		switch event.Type {
		case protocol.TypeRunCompleted, protocol.TypeRunFailed, protocol.TypeRunCancelled:
			if len(original) == 0 {
				r.fail(accepted, "this runner recorded no events for the run it asked to replay, so it cannot tell whether the replay re-delivered that run; an endpoint that declines the control is reported as unsupported, not as a replay it accepted")
				return
			}
			if index, detail := firstDivergence(original, replayed); index >= 0 {
				r.fail(accepted, detail)
				return
			}
			r.pass(accepted)
			return
		}
	}
}

type runEvent struct {
	id       protocol.EnvelopeID
	typ      protocol.EnvelopeType
	sequence uint64
}

func (e runEvent) String() string {
	return fmt.Sprintf("%s %s@%d", e.id, e.typ, e.sequence)
}

func isTerminalRunEvent(typ protocol.EnvelopeType) bool {
	switch typ {
	case protocol.TypeRunCompleted, protocol.TypeRunFailed, protocol.TypeRunCancelled:
		return true
	}
	return false
}

func runEventSignature(envelopes []protocol.Envelope, run protocol.RunID) []runEvent {
	var signature []runEvent
	for _, envelope := range envelopes {
		if envelope.RunID != run || envelope.Sequence == nil {
			continue
		}
		signature = append(signature, runEvent{id: envelope.ID, typ: envelope.Type, sequence: *envelope.Sequence})
		if isTerminalRunEvent(envelope.Type) {
			return signature
		}
	}
	return signature
}

func firstDivergence(original, replayed []runEvent) (int, string) {
	for i, want := range original {
		if i >= len(replayed) {
			return i, fmt.Sprintf("the replay ended after %d of the run's %d events, so %s was never re-delivered", len(replayed), len(original), want)
		}
		if got := replayed[i]; got != want {
			return i, fmt.Sprintf("event %d of the replay is %s, not %s", i, got, want)
		}
	}
	if len(replayed) > len(original) {
		return len(original), fmt.Sprintf("the replay delivered %s after the run had already ended at %d events", replayed[len(original)], len(original))
	}
	return -1, ""
}
