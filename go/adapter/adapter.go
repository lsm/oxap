package adapter

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strings"

	"github.com/lsm/oxap/go/protocol"
)

type Adapter interface {
	Probe(context.Context) (Descriptor, error)
	Open(context.Context, OpenRequest) (Session, error)
}

type Admitter interface {
	Admit(context.Context, OpenRequest) error
}

type SubmitRequest struct {
	Request    protocol.MessageSubmitRequest
	EnvelopeID protocol.EnvelopeID
}

type Session interface {
	Submit(context.Context, SubmitRequest) (protocol.MessageSubmitResponse, EventStream, error)
	State(context.Context) (protocol.SessionState, error)
	Resolve(context.Context, InteractionResolution) error
	Cancel(context.Context, protocol.RunID) (protocol.RunCancelResponse, error)
	Resume(context.Context, ResumeRequest) (Recovery, EventStream, error)
	Close(context.Context) error
}

type TaskCanceller interface {
	CancelTask(context.Context, protocol.TaskID) (protocol.SessionTaskCancelResponse, error)
}

type TaskOutputReader interface {
	TaskOutput(context.Context, protocol.TaskID, *uint64) (protocol.SessionTaskOutputResponse, error)
}

type SessionEventSource interface {
	SessionEvents() EventStream
}

type Catalog struct {
	Revision string

	Models protocol.ModelsResponse
}

type ModelLister interface {
	Models(context.Context, protocol.ModelsRequest) (Catalog, error)
}

type CompactRequest struct {
	Request    protocol.SessionCompactRequest
	EnvelopeID protocol.EnvelopeID
}

type Compactor interface {
	Compact(context.Context, CompactRequest) (protocol.SessionCompactResponse, EventStream, error)
}

type ModelSwitcher interface {
	SwitchModel(context.Context, protocol.SessionModelSwitchRequest) (protocol.SessionModelSwitchResponse, protocol.SessionState, error)
}

type SettingsUpdater interface {
	UpdateSettings(context.Context, protocol.SessionSettingsUpdateRequest) (protocol.SessionSettingsUpdateResponse, protocol.SessionState, error)
}

type EventStream <-chan Result

type Result struct {
	Envelope protocol.Envelope
	Error    error
}

type Descriptor struct {
	Capabilities               protocol.CapabilityDescriptor
	CapabilityRevision         string
	Journal                    JournalDescriptor
	MaxActiveRunsPerSession    int
	InteractiveGates           bool
	CancellationTarget         string
	CancellationImplementation string
}

type JournalDescriptor struct {
	Scope       string
	Persistence string
	Replay      protocol.SupportLevel
	Capacity    int
}

type OpenRequest struct {
	Message     *protocol.OpenMessage
	SessionID   protocol.SessionID
	Participant protocol.Participant
	Metadata    map[string]any

	ToolSources []protocol.ToolSourceAttachment

	Tools []protocol.ToolDefinition

	AllowDegradedFeatures []string

	Reopen bool

	WithdrawHeld []protocol.RunID

	NativeSessionID string

	BoundModelID string

	ReasoningLevel protocol.ReasoningLevel

	CompactionPolicy *protocol.CompactionPolicy

	ToolChoice  json.RawMessage
	SkillChoice *protocol.SkillChoice

	Adopted bool
}

type NativeSession interface {
	NativeSessionID() string
}

type QueueOwner interface {
	OwnsQueuedPrompts() bool
}

type NativeListing struct {
	NativeID    string
	Title       string
	Directory   string
	UpdatedAtMS int64
	Running     bool
	Link        string
}

type NativeListRequest struct {
	Directory string
	Limit     int
}

type NativeLister interface {
	NativeList(context.Context, NativeListRequest) ([]NativeListing, error)
}

type NativeSearchRequest struct {
	Directory string
	Limit     int
	Term      string
}

type NativeSearcher interface {
	NativeSearch(context.Context, NativeSearchRequest) ([]NativeListing, error)
}

type NativeTurn struct {
	Role string
	Text string
	AtMS int64
}

type NativeReadRequest struct {
	NativeID  string
	Directory string
	MaxTurns  int
}

type NativeReader interface {
	NativeRead(context.Context, NativeReadRequest) ([]NativeTurn, error)
}

type TranscriptRequest struct {
	NativeID  string
	Directory string
	Cursor    string
	Limit     int
}

type TranscriptLoader interface {
	TranscriptLoad(context.Context, TranscriptRequest) (protocol.TranscriptLoadResponse, error)
}

type NativeLinker interface {
	NativeLink(nativeID string) string
}

func (r OpenRequest) AllowsDegraded(key string) bool {
	return slices.Contains(r.AllowDegradedFeatures, key)
}

type SkillCatalog struct {
	Revision string
	Skills   protocol.SkillsListResponse
}

type SkillLister interface {
	Skills(context.Context, protocol.SkillsListRequest) (SkillCatalog, error)
}

type ToolCatalog struct {
	Revision string

	Tools protocol.ToolsListResponse
}

type ToolLister interface {
	Tools(context.Context, protocol.ToolsListRequest) (ToolCatalog, error)
}

var ErrToolCatalogUnavailable = errors.New("adapter: no portable tool catalog is served")

type InteractionResolution struct {
	RunID       protocol.RunID
	RespondedBy protocol.ParticipantID
	Permission  *protocol.PermissionResolveRequest
	Input       *protocol.UserInputResolveRequest
}

type CallResolution struct {
	RequestID protocol.EnvelopeID
	Request   protocol.ActionCallResolveRequest
}

type CallResolver interface {
	ResolveCall(context.Context, CallResolution) (protocol.ActionCallResolveResponse, error)
}

type ResumeRequest struct {
	RunID         protocol.RunID
	AfterSequence uint64
}

type Recovery struct {
	State           protocol.SessionState
	RunID           protocol.RunID
	RequestedAfter  uint64
	ReplayedFrom    uint64
	ReplayedThrough uint64
	ReplayGap       *ReplayGap
}

type ReplayGap struct {
	RequestedAfter  uint64
	OldestAvailable uint64
	LatestAvailable uint64
}

func (g *ReplayGap) Error() string { return "adapter: requested replay cursor is no longer retained" }

var (
	ErrSessionClosed       = errors.New("adapter: session closed")
	ErrInvalidParticipant  = errors.New("adapter: participant identity is required")
	ErrUnsupportedInput    = errors.New("adapter: unsupported input")
	ErrRunActive           = errors.New("adapter: a run is already active")
	ErrInvalidSubmission   = errors.New("adapter: invalid submission")
	ErrInvalidRequest      = errors.New("adapter: invalid request")
	ErrRunNotFound         = errors.New("adapter: run not found")
	ErrReplayCursorFuture  = errors.New("adapter: replay cursor is newer than the run")
	ErrRunAlreadyTerminal  = errors.New("adapter: run already completed or failed")
	ErrInteractionNotFound = errors.New("adapter: interaction not found")
	ErrInteractionResolved = errors.New("adapter: interaction already resolved")
	ErrWrongResponder      = errors.New("adapter: interaction resolved by undeclared participant")
	ErrInvalidResolution   = errors.New("adapter: invalid interaction resolution")
	ErrEventStreamOverflow = errors.New("adapter: event stream consumer fell behind; resume from the last sequence")
	ErrInvalidSteerTarget  = errors.New("adapter: steer target cannot take guidance")
	ErrInvalidCursor       = errors.New("adapter: a cursor this endpoint did not mint, or one naming another session")
)

var ErrModelNotFound = errors.New("adapter: model is not in the effective catalog")

var ErrUnknownSession = errors.New("serve: unknown session")

type UnknownSessionError struct {
	ID protocol.SessionID
}

func (e *UnknownSessionError) Error() string { return fmt.Sprintf("no session %q", e.ID) }
func (e *UnknownSessionError) Unwrap() error { return ErrUnknownSession }

const (
	SteerReasonNoActiveRun   = "no_active_run"
	SteerReasonTerminal      = "terminal"
	SteerReasonQueued        = "queued"
	SteerReasonUnknownTarget = "unknown_target"
	SteerReasonNotSteerable  = "not_steerable"
	SteerReasonCrossSession  = "cross_session"
)

type InvalidSteerTargetError struct {
	RunID  protocol.RunID
	Reason string

	TargetSequence *uint64
}

func (e *InvalidSteerTargetError) Error() string {
	return fmt.Sprintf("%s: run %q is %s", ErrInvalidSteerTarget.Error(), e.RunID, e.Reason)
}
func (e *InvalidSteerTargetError) Unwrap() error { return ErrInvalidSteerTarget }

func RefuseUnadvertisedControls(request protocol.MessageSubmitRequest, advertised ...string) error {
	offers := func(key string) bool { return slices.Contains(advertised, key) }

	for _, control := range []struct {
		key     string
		present bool
	}{
		{protocol.FeatureInstructions, request.Instructions != nil},
		{protocol.FeatureModelSelection, request.ModelID != nil},
		{protocol.FeatureSkillSelection, request.SkillChoice != nil},
		{protocol.FeatureStructuredOutput, len(request.OutputSchema) > 0},
		{protocol.FeatureToolSelection, len(request.ToolChoice) > 0},
	} {
		if control.present && !offers(control.key) {
			return &UnsupportedControlError{Feature: control.key, Reason: ControlUnadvertised}
		}
	}
	if key := deliveryFeature(request.Delivery); key != "" && !offers(key) {
		return &UnsupportedControlError{Feature: key, Reason: ControlUnadvertised}
	}
	return nil
}

func deliveryFeature(mode protocol.RequestedDeliveryMode) string {
	switch mode {
	case protocol.DeliveryQueue:
		return protocol.FeatureDeliveryQueue
	case protocol.DeliverySteer:
		return protocol.FeatureDeliverySteer
	case protocol.DeliveryBTW:
		return protocol.FeatureDeliveryBTW
	}
	return ""
}

func RefuseUnadvertisedToolSources(request OpenRequest, disclosed ...protocol.FeatureSupport) error {
	if len(request.ToolSources) == 0 {
		return nil
	}
	for _, support := range disclosed {
		if support.Level == "" || support.Level == protocol.SupportUnavailable {
			continue
		}
		if support.DisclosesMode(protocol.ModeSessionOpen) {
			return nil
		}
	}
	return &UnsupportedControlError{Feature: protocol.FeatureToolSourcesAttach, Reason: ControlUnadvertised}
}

func OpenSettingKeys(level protocol.ReasoningLevel, policy *protocol.CompactionPolicy) []string {
	var keys []string
	if level != "" {
		keys = append(keys, protocol.FeatureSessionReasoning)
	}
	if policy != nil {
		keys = append(keys, protocol.FeatureCompactionPolicy)
	}
	return keys
}

func SessionSelectionKeys(tool json.RawMessage, skill *protocol.SkillChoice) []string {
	var keys []string
	if skill != nil {
		keys = append(keys, protocol.FeatureSessionSkillSelection)
	}
	if tool != nil {
		keys = append(keys, protocol.FeatureSessionToolSelection)
	}
	return keys
}

func OpenSettingField(key string) string {
	switch key {
	case protocol.FeatureSessionReasoning:
		return "reasoning_level"
	case protocol.FeatureCompactionPolicy:
		return "compaction_policy"
	case protocol.FeatureSessionToolSelection:
		return "tool_choice"
	case protocol.FeatureSessionSkillSelection:
		return "skill_choice"
	}
	return ""
}

func RefuseUnadvertisedSettings(request OpenRequest, descriptor protocol.CapabilityDescriptor) error {
	keys := OpenSettingKeys(request.ReasoningLevel, request.CompactionPolicy)
	for _, key := range append(keys, SessionSelectionKeys(request.ToolChoice, request.SkillChoice)...) {
		support, advertised := descriptor.EffectiveSupport(key)
		if !advertised || support.Level == "" || support.Level == protocol.SupportUnavailable || !support.DisclosesMode(protocol.ModeSessionOpen) {
			return &UnsupportedControlError{Feature: key, Reason: ControlUnadvertised, Field: OpenSettingField(key)}
		}
		if support.Level == protocol.SupportDegraded && !slices.Contains(request.AllowDegradedFeatures, key) {
			return &DegradedControlError{Feature: key}
		}
	}
	return nil
}

func RefuseUnadvertisedLiveSettings(request protocol.SessionSettingsUpdateRequest, descriptor protocol.CapabilityDescriptor) error {
	for _, key := range OpenSettingKeys(request.ReasoningLevel, request.CompactionPolicy) {
		support, advertised := descriptor.EffectiveSupport(key)
		if !advertised || support.Level == "" || support.Level == protocol.SupportUnavailable || !support.DisclosesMode(protocol.ModeSessionLive) {
			return &UnsupportedControlError{Feature: key, Reason: ControlUnadvertised, Field: OpenSettingField(key)}
		}
		if support.Level == protocol.SupportDegraded && !request.AllowsDegraded(key) {
			return &DegradedControlError{Feature: key}
		}
	}
	return nil
}

func RefuseUnadvertisedTools(request OpenRequest, disclosed ...protocol.FeatureSupport) error {
	if len(request.Tools) == 0 {
		return nil
	}
	for _, support := range disclosed {
		if support.Level != "" && support.Level != protocol.SupportUnavailable {
			return nil
		}
	}
	return &UnsupportedControlError{Feature: protocol.FeatureToolsProvide, Reason: ControlUnadvertised}
}

func DuplicateEnvironmentName(entries []string) string {
	if len(entries) < 2 {
		return ""
	}
	seen := make(map[string]bool, len(entries))
	for _, entry := range entries {
		name, _, _ := strings.Cut(entry, "=")
		if seen[name] {
			return name
		}
		seen[name] = true
	}
	return ""
}

type UnsupportedControlError struct {
	Feature string
	Reason  string

	Tool, Field, Source string
	Detail              string
}

const (
	ControlUnadvertised  = "unadvertised"
	ControlUnsatisfiable = "unsatisfiable"
)

func (e *UnsupportedControlError) Error() string {
	if e.Detail != "" {
		return fmt.Sprintf("%s: %s (%s): %s", ErrUnsupportedInput.Error(), e.Feature, e.Reason, e.Detail)
	}
	return fmt.Sprintf("%s: %s (%s)", ErrUnsupportedInput.Error(), e.Feature, e.Reason)
}
func (e *UnsupportedControlError) Unwrap() error { return ErrUnsupportedInput }

type DegradedControlError struct{ Feature string }

func (e *DegradedControlError) Error() string {
	return fmt.Sprintf("%s: %s is degraded and was not opted into", ErrUnsupportedInput.Error(), e.Feature)
}
func (e *DegradedControlError) Unwrap() error { return ErrUnsupportedInput }

type ModelNotFoundError struct{ ModelID string }

func (e *ModelNotFoundError) Error() string {
	return fmt.Sprintf("%s: %q", ErrModelNotFound.Error(), e.ModelID)
}
func (e *ModelNotFoundError) Unwrap() error { return ErrModelNotFound }

type RunTerminalError struct {
	RunID  protocol.RunID
	Status protocol.RunStatus
}

func (e *RunTerminalError) Error() string { return ErrRunAlreadyTerminal.Error() }
func (e *RunTerminalError) Unwrap() error { return ErrRunAlreadyTerminal }
