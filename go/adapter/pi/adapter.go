package pi

import (
	"context"
	"errors"
	"fmt"
	"github.com/lsm/oxap/harnesses"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
	"time"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/pi/internal/native"
	"github.com/lsm/oxap/go/adapter/pi/internal/rpc"
	"github.com/lsm/oxap/go/protocol"
)

var (
	pin                = harnesses.Current("pi")
	PinnedVersion      = pin.EndpointVersion
	PinnedCommit       = pin.Source("pi").Commit
	CapabilityRevision = pin.CapabilityRevision
	CorpusDirectory    = pin.Corpus
)

const (
	endpointID             = "pi.rpc"
	defaultJournalCapacity = 256
)

var (
	ErrNativeProtocol   = errors.New("pi adapter: invalid native protocol observation")
	ErrUnsupportedInput = errors.New("pi adapter: unsupported input")
)

type Client interface {
	Call(context.Context, native.Command, any) error
	Respond(context.Context, native.ExtensionUIResponse) error
	Inbound() <-chan rpc.Inbound
	Done() <-chan struct{}
	Err() error
	Close() error
}

type ClientFactory interface {
	Start(context.Context) (Client, native.SessionState, error)
}
type ClientFactoryFunc func(context.Context) (Client, native.SessionState, error)

func (f ClientFactoryFunc) Start(ctx context.Context) (Client, native.SessionState, error) {
	return f(ctx)
}

type ProcessBridge interface {
	ClientHandle() Client
	InitialSessionState() native.SessionState
	Done() <-chan struct{}
	WaitError() error
	Close(context.Context) error
}
type ProcessFactory interface {
	Start(context.Context, rpc.ProcessConfig) (ProcessBridge, error)
}
type ProcessFactoryFunc func(context.Context, rpc.ProcessConfig) (ProcessBridge, error)

func (f ProcessFactoryFunc) Start(ctx context.Context, c rpc.ProcessConfig) (ProcessBridge, error) {
	return f(ctx, c)
}

type Config struct {
	Factory            ClientFactory
	ProcessFactory     ProcessFactory
	Executable         string
	Args               []string
	Environment        []string
	WorkingDirectory   string
	Clock              base.Clock
	IDs                base.IDGenerator
	JournalCapacity    int
	FrameLimit         int
	QueueCapacity      int
	WriteQueueCapacity int
	ShutdownTimeout    time.Duration
}

type Adapter struct {
	config Config
	clock  base.Clock
	ids    base.IDGenerator
}

func New(config Config) (*Adapter, error) {
	if config.Factory == nil {
		for _, arg := range config.Args {
			if arg == "--" {
				return nil, errors.New("pi adapter: standalone -- prevents enforced extension disabling")
			}
			if arg == "--extension" || arg == "-e" || strings.HasPrefix(arg, "--extension=") {
				return nil, errors.New("pi adapter: explicit extensions are incompatible with canonical prompt admission")
			}
		}
	}
	if config.Factory == nil && config.ProcessFactory == nil && config.Executable == "" {
		return nil, errors.New("pi adapter: factory or executable is required")
	}
	if config.Executable != "" && (config.WorkingDirectory == "" || !filepath.IsAbs(config.WorkingDirectory)) {
		return nil, errors.New("pi adapter: absolute working directory is required")
	}
	if config.Clock == nil {
		config.Clock = systemClock{}
	}
	if config.IDs == nil {
		config.IDs = &sequenceIDs{}
	}
	if config.JournalCapacity <= 0 {
		config.JournalCapacity = defaultJournalCapacity
	}
	if config.ProcessFactory == nil {
		config.ProcessFactory = ProcessFactoryFunc(func(ctx context.Context, c rpc.ProcessConfig) (ProcessBridge, error) {
			p, err := rpc.Start(ctx, c)
			if err != nil {
				return nil, err
			}
			return &rpcProcess{Process: p}, nil
		})
	}
	return &Adapter{config: config, clock: config.Clock, ids: config.IDs}, nil
}

func (a *Adapter) start(ctx context.Context, selection []string) (Client, native.SessionState, error) {
	config := a.config
	if config.Factory != nil {
		return config.Factory.Start(ctx)
	}
	args := append(slices.Clone(config.Args), "--no-extensions")
	args = append(args, selection...)
	pc := rpc.ProcessConfig{Path: config.Executable, Args: args, Dir: config.WorkingDirectory, Env: slices.Clone(config.Environment), FrameLimit: config.FrameLimit, QueueCapacity: config.QueueCapacity, WriteQueueCapacity: config.WriteQueueCapacity, ShutdownTimeout: config.ShutdownTimeout}
	bridge, err := config.ProcessFactory.Start(ctx, pc)
	if err != nil {
		return nil, native.SessionState{}, err
	}
	return &processClient{Client: bridge.ClientHandle(), bridge: bridge}, bridge.InitialSessionState(), nil
}

type rpcProcess struct{ *rpc.Process }

func (p *rpcProcess) ClientHandle() Client                     { return p.Client }
func (p *rpcProcess) InitialSessionState() native.SessionState { return p.InitialState }

type processClient struct {
	Client
	bridge ProcessBridge
}

func (p *processClient) Done() <-chan struct{} { return p.bridge.Done() }
func (p *processClient) Err() error {
	if err := p.bridge.WaitError(); err != nil {
		return err
	}
	return p.Client.Err()
}
func (p *processClient) Close() error {
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	return p.bridge.Close(ctx)
}

func (a *Adapter) Probe(ctx context.Context) (base.Descriptor, error) {
	if err := ctx.Err(); err != nil {
		return base.Descriptor{}, err
	}
	return base.Descriptor{Capabilities: protocol.CapabilityDescriptor{Endpoint: protocol.EndpointDescriptor{ID: endpointID, Name: "Pi RPC Adapter", Version: PinnedVersion, Adapter: "pi-rpc-stdio"}, ProtocolVersions: []string{protocol.Version}, Profiles: []string{protocol.Profile}, Features: advertisedFeatures()}, CapabilityRevision: CapabilityRevision, Journal: base.JournalDescriptor{Scope: "session", Persistence: "process_memory", Replay: protocol.SupportDegraded, Capacity: a.config.JournalCapacity}, MaxActiveRunsPerSession: 1, InteractiveGates: false, CancellationTarget: "run", CancellationImplementation: "native_abort_with_agent_settled_authority"}, nil
}

func advertisedFeatures() map[string]protocol.FeatureSupport {
	return map[string]protocol.FeatureSupport{
		"protocol.initialize":            {Level: protocol.SupportEmulated, Reason: "Pi has no negotiation; readiness is a get_state handshake"},
		"capabilities":                   {Level: protocol.SupportEmulated, Reason: "conservative descriptor synthesized for the pinned RPC vocabulary"},
		protocol.FeatureOpenReopen:       {Level: protocol.SupportNative, Reason: reopenSupportReason},
		"session.open":                   {Level: protocol.SupportEmulated, Reason: "one ready Pi process is associated with one OXAP session"},
		"session.state":                  {Level: protocol.SupportEmulated, Reason: "adapter projection reconciled with get_state"},
		"session.message.submit":         {Level: protocol.SupportEmulated, Reason: "successful prompt response proves admission only"},
		"session.message.delivery.auto":  {Level: protocol.SupportEmulated, Reason: "idle auto is normalized to native prompt/start"},
		"session.message.delivery.queue": {Level: protocol.SupportUnavailable, Reason: "v0.1 admission cannot expose Pi queued prompt semantics safely"},
		"session.message.delivery.steer": {Level: protocol.SupportEmulated, Reason: "guidance rides Pi's native steer command and settles at the turn boundary Pi injects it"},
		"run.streaming":                  {Level: protocol.SupportNative}, "run.status": {Level: protocol.SupportEmulated},
		"run.cancel":                         {Level: protocol.SupportDegraded, Reason: "abort intent is local; agent_settled remains terminal authority"},
		"run.resume":                         {Level: protocol.SupportDegraded, Reason: "bounded process-memory replay"},
		"run.reconciliation":                 {Level: protocol.SupportEmulated, Reason: "get_state reconciles streaming state"},
		"run.replay":                         {Level: protocol.SupportDegraded, Reason: "bounded adapter journal; gaps explicit"},
		"action.tools":                       {Level: protocol.SupportDegraded, Reason: "observed tool lifecycle only; no portable catalog"},
		"action.tools.execute":               {Level: protocol.SupportUnavailable, Reason: "Pi executes tools internally"},
		"action.permissions":                 {Level: protocol.SupportUnavailable, Reason: "extension dialogs are generic user input, not permissions"},
		protocol.FeatureSessionToolSelection: {Level: protocol.SupportNative, Scope: protocol.ScopeSession, Modes: []string{protocol.ModeSessionOpen}, Reason: "Pi applies tool names at process start"},
		protocol.FeatureSessionReasoning:     {Level: protocol.SupportNative, Modes: []string{protocol.ModeSessionOpen, protocol.ModeSessionLive}, Reason: "set_thinking_level once the process is ready and again between runs, confirmed by get_state; a level Pi does not run the model at is refused, and a live change restores the level it replaced"},
		protocol.FeatureSessionCompact:       {Level: protocol.SupportNative, Reason: "a compaction request on an idle session runs Pi's compact command, with focus as its custom instructions; Pi never continues the turn, so continue is refused"},
		protocol.FeatureRunCompaction:        {Level: protocol.SupportNative, Reason: "Pi's compaction_start and compaction_end inside a prompt run, threshold and overflow alike, become the run's compaction events; it compacts before agent_settled, so the run is still open"},
		protocol.FeatureCompactionPolicy:     {Level: protocol.SupportNative, Modes: []string{protocol.ModeSessionOpen, protocol.ModeSessionLive}, Reason: "set_auto_compaction switches Pi's own threshold on or off, at open and between runs; its threshold is a settings-file reserve, so share and tokens are refused"},
	}
}

func (a *Adapter) Open(ctx context.Context, req base.OpenRequest) (base.Session, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}

	if err := base.RefuseUnadvertisedToolSources(req); err != nil {
		return nil, err
	}

	if err := base.RefuseUnadvertisedTools(req); err != nil {
		return nil, err
	}

	if req.Participant.ID == "" {
		return nil, base.ErrInvalidParticipant
	}
	descriptor, err := a.Probe(ctx)
	if err != nil {
		return nil, err
	}
	if err := base.RefuseUnadvertisedSettings(req, descriptor.Capabilities); err != nil {
		return nil, err
	}
	if err := refuseUnsatisfiablePolicy(req.CompactionPolicy); err != nil {
		return nil, err
	}
	var binding sessionBinding
	if req.Reopen {
		var err error
		binding, err = readBinding(req.NativeSessionID)
		if err != nil {
			return nil, reopenRefusal(err)
		}
	}
	choice, err := openingChoice(req, binding)
	if err != nil {
		return nil, err
	}
	flags, err := a.toolFlags(choice)
	if err != nil {
		return nil, err
	}
	client, initial, err := a.start(ctx, flags)
	if err != nil {
		return nil, err
	}
	if err := validateState(initial); err != nil {
		_ = client.Close()
		return nil, fmt.Errorf("%w: initial state: %v", ErrNativeProtocol, err)
	}
	if initial.IsStreaming {
		_ = client.Close()
		return nil, fmt.Errorf("%w: initial state is already streaming", ErrNativeProtocol)
	}
	if req.Reopen {
		initial, err = reopenSession(ctx, client, binding)
		if err != nil {
			_ = client.Close()
			if ctx.Err() != nil {
				return nil, ctx.Err()
			}
			return nil, reopenRefusal(err)
		}
	}
	id := req.SessionID
	if id == "" {
		id = protocol.SessionID(a.ids.NewID("session"))
	}
	now := a.clock.Now().UnixMilli()
	s := &Session{client: client, inbound: client.Inbound(), clock: a.clock, ids: a.ids, capacity: a.config.JournalCapacity, nativeID: initial.SessionID, participant: req.Participant.ID, state: protocol.SessionState{SessionID: id, Status: protocol.SessionIdle, CurrentModelID: nativeModelID(initial.Model), UpdatedAtMS: now, ToolChoice: slices.Clone(choice)}, nativeState: initial, runs: map[protocol.RunID]*runState{}, tools: map[string]*toolState{}, interactions: map[protocol.InteractionID]*inputState{}, stop: make(chan struct{})}
	if initial.IsStreaming {
		s.state.Status = protocol.SessionRunning
	}
	s.nativeBinding = encodeBindingChoice(initial, choice)
	if req.Reopen {
		s.restoreState(initial)
	}
	go s.dispatch()
	if err := s.applySettings(ctx, req); err != nil {
		_ = s.Close(context.Background())
		return nil, err
	}
	return s, nil
}

func (s *Session) applySettings(ctx context.Context, req base.OpenRequest) error {
	if policy := req.CompactionPolicy; policy != nil {
		enabled := policy.Kind == protocol.CompactionAuto
		if err := s.callStrict(ctx, native.Command{Type: native.CommandSetAutoCompaction, Enabled: native.Bool(enabled)}, nil); err != nil {
			return err
		}
		s.mu.Lock()
		s.state.CompactionPolicy = policy
		s.mu.Unlock()
	}
	if req.ReasoningLevel == "" {
		return nil
	}
	if err := s.callStrict(ctx, native.Command{Type: native.CommandSetThinkingLevel, Level: native.ThinkingLevel(req.ReasoningLevel)}, nil); err != nil {
		return err
	}
	var confirmed native.SessionState
	if err := s.callStrict(ctx, native.Command{Type: native.CommandGetState}, &confirmed); err != nil {
		return err
	}
	if string(confirmed.ThinkingLevel) != string(req.ReasoningLevel) {
		return &base.UnsupportedControlError{Feature: protocol.FeatureSessionReasoning, Reason: base.ControlUnsatisfiable, Field: "reasoning_level", Detail: fmt.Sprintf("Pi runs this model at %s, not %s", confirmed.ThinkingLevel, req.ReasoningLevel)}
	}
	s.mu.Lock()
	s.reportsLevel = true
	s.state.ReasoningLevel = req.ReasoningLevel
	s.mu.Unlock()
	return nil
}

func refuseUnsatisfiablePolicy(policy *protocol.CompactionPolicy) error {
	if policy != nil && policy.Kind != protocol.CompactionAuto && policy.Kind != protocol.CompactionOff {
		return &base.UnsupportedControlError{Feature: protocol.FeatureCompactionPolicy, Reason: base.ControlUnsatisfiable, Field: "compaction_policy", Detail: "Pi switches its own compaction on or off; its threshold lives in a settings file"}
	}
	return nil
}

func validateState(s native.SessionState) error {
	if s.SessionID == "" || s.MessageCount < 0 || s.PendingMessageCount < 0 {
		return errors.New("missing identity or negative counts")
	}
	validMode := func(v native.QueueMode) bool { return v == native.QueueAll || v == native.QueueOneAtATime }
	if !validMode(s.SteeringMode) || !validMode(s.FollowUpMode) {
		return errors.New("invalid queue mode")
	}
	switch s.ThinkingLevel {
	case native.ThinkingOff, native.ThinkingMinimal, native.ThinkingLow, native.ThinkingMedium, native.ThinkingHigh, native.ThinkingXHigh, native.ThinkingMax:
	default:
		return errors.New("invalid thinking level")
	}
	return nil
}

type systemClock struct{}

func (systemClock) Now() time.Time { return time.Now() }

type sequenceIDs struct{ next atomic.Uint64 }

func (g *sequenceIDs) NewID(kind string) string { return fmt.Sprintf("%s-%d", kind, g.next.Add(1)) }

var _ base.Adapter = (*Adapter)(nil)
