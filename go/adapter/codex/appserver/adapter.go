package appserver

import (
	"context"
	"errors"
	"fmt"
	"maps"
	"sync"
	"sync/atomic"
	"time"

	"github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/codex/appserver/internal/native"
	"github.com/lsm/oxap/go/adapter/codex/appserver/internal/rpc"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/harnesses"
)

var (
	pin                = harnesses.Current("codex-app-server")
	CodexCommit        = pin.EndpointVersion
	CapabilityRevision = pin.CapabilityRevision
	CorpusDirectory    = pin.Corpus
)

const (
	endpointID             = "codex.app-server"
	defaultJournalCapacity = 256
	clientVersion          = "0.1"
)

var (
	ErrNativeProtocol   = errors.New("codex app-server adapter: invalid native protocol observation")
	ErrUnsupportedInput = errors.New("codex app-server adapter: unsupported input")
)

type Client interface {
	Call(context.Context, string, any, any) error
	Notify(context.Context, string, any) error

	Inbound() <-chan rpc.InboundMessage
	Done() <-chan struct{}
	Err() error
	Close() error
}

type ClientFactory interface {
	Start(context.Context) (Client, error)
}

type ClientFactoryFunc func(context.Context) (Client, error)

func (factory ClientFactoryFunc) Start(ctx context.Context) (Client, error) { return factory(ctx) }

type Config struct {
	Factory          ClientFactory
	Executable       string
	Args             []string
	Environment      []string
	WorkingDirectory string
	Model            string
	ApprovalPolicy   string
	Sandbox          string
	ResumeThreadID   string
	Clock            adapter.Clock
	IDs              adapter.IDGenerator
	JournalCapacity  int
	FrameLimit       int
	ShutdownTimeout  time.Duration
}

type Adapter struct {
	config   Config
	clock    adapter.Clock
	ids      adapter.IDGenerator
	native   nativeServer
	discover func()
	images   imageModels
}

func New(config Config) (*Adapter, error) {
	if config.Factory == nil && config.Executable == "" {
		return nil, errors.New("codex app-server adapter: factory or executable is required")
	}
	clock := config.Clock
	if clock == nil {
		clock = systemClock{}
	}
	ids := config.IDs
	if ids == nil {
		ids = &sequenceIDs{}
	}
	if config.JournalCapacity <= 0 {
		config.JournalCapacity = defaultJournalCapacity
	}
	implementation := &Adapter{clock: clock, ids: ids}
	if config.Factory == nil {
		implementation.discover = sync.OnceFunc(implementation.discoverImages)
		processConfig := rpc.ProcessConfig{
			Path: config.Executable, Args: append(append([]string(nil), config.Args...), "-c", "thread_unload_delay_secs=0"), Env: config.Environment,
			Dir: config.WorkingDirectory, FrameLimit: config.FrameLimit,
			ShutdownTimeout: config.ShutdownTimeout,
			ClientInfo:      rpc.ClientInfo{Name: "oxap", Version: clientVersion},
		}
		config.Factory = ClientFactoryFunc(func(ctx context.Context) (Client, error) {
			process, err := rpc.Start(ctx, processConfig)
			if err != nil {
				return nil, err
			}
			return &processClient{Process: process}, nil
		})
	}
	implementation.config = config
	return implementation, nil
}

type processClient struct{ *rpc.Process }

func (client *processClient) Call(ctx context.Context, method string, params any, result any) error {
	return client.Process.Client.Call(ctx, method, params, result)
}

func (client *processClient) CallQuery(ctx context.Context, method string, params any, result any) error {
	return client.Process.Client.CallQuery(ctx, method, params, result)
}

func (client *processClient) Notify(ctx context.Context, method string, params any) error {
	return client.Process.Client.Notify(ctx, method, params)
}

func (client *processClient) Inbound() <-chan rpc.InboundMessage {
	return client.Process.Client.Inbound()
}

func (client *processClient) Done() <-chan struct{} { return client.Process.Client.Done() }
func (client *processClient) Err() error            { return client.Process.Client.Err() }

func (client *processClient) Close() error {
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	return client.Process.Close(ctx)
}

func (implementation *Adapter) Probe(context.Context) (adapter.Descriptor, error) {
	features := advertisedFeatures()
	revision := pin.RustCapabilityRevision
	if implementation.discover != nil {
		implementation.discover()
	}
	model := implementation.config.Model
	if model == "" {
		model = implementation.images.defaultModel
	}
	if implementation.images.ids[model] {
		features[protocol.FeatureContentImage] = protocol.FeatureSupport{Level: protocol.SupportNative, Reason: "inline image input on the configured model; a per-turn model must also advertise image input"}
		revision += "-image"
	}
	endpoint := protocol.EndpointDescriptor{ID: endpointID, Name: "Codex app-server Adapter", Version: CodexCommit, Adapter: "codex-appserver-stdio"}
	return adapter.Descriptor{
		Capabilities:               protocol.CapabilityDescriptor{Endpoint: endpoint, ProtocolVersions: []string{protocol.Version}, Profiles: []string{protocol.Profile}, Features: features},
		CapabilityRevision:         revision,
		Journal:                    adapter.JournalDescriptor{Scope: "session", Persistence: "process_memory", Replay: protocol.SupportDegraded, Capacity: implementation.config.JournalCapacity},
		MaxActiveRunsPerSession:    1,
		InteractiveGates:           true,
		CancellationTarget:         "run",
		CancellationImplementation: "native_turn_interrupt",
	}, nil
}

func advertisedFeatures() map[string]protocol.FeatureSupport {
	return map[string]protocol.FeatureSupport{
		"protocol.initialize":           {Level: protocol.SupportNative},
		"capabilities":                  {Level: protocol.SupportNative},
		"session.open":                  {Level: protocol.SupportNative},
		"session.state":                 {Level: protocol.SupportNative},
		"session.message.submit":        {Level: protocol.SupportNative},
		"session.message.delivery.auto": {Level: protocol.SupportNative},

		protocol.FeatureSkillsList:       {Level: protocol.SupportNative},
		protocol.FeatureSkillSelection:   {Level: protocol.SupportDegraded, Scope: protocol.ScopeRun, Reason: skillSelectionReason},
		protocol.FeatureToolSelection:    toolSelectionFeature(),
		protocol.FeatureToolsList:        {Level: protocol.SupportDegraded, Reason: "MCP tools only"},
		protocol.FeatureModelSelection:   {Level: protocol.SupportNative, Scope: protocol.ScopeRun, Reason: "turn/start carries the model for one turn"},
		protocol.FeatureInstructions:     {Level: protocol.SupportUnavailable, Reason: "this pin exposes no per-turn instruction override"},
		protocol.FeatureStructuredOutput: {Level: protocol.SupportNative, Reason: "turn/start.outputSchema constrains the turn's final assistant message"},
		"run.streaming":                  {Level: protocol.SupportNative},
		"run.status":                     {Level: protocol.SupportNative},
		"run.cancel":                     {Level: protocol.SupportNative, Reason: "turn/interrupt targets an exact native thread and turn; settlement is asynchronous"},
		"run.resume":                     {Level: protocol.SupportDegraded, Reason: "thread/resume restores native attachment; canonical replay is bounded process memory"},
		"run.reconciliation":             {Level: protocol.SupportEmulated, Reason: "state is the adapter's canonical projection of native observations"},
		"run.replay":                     {Level: protocol.SupportDegraded, Reason: "only adapter-emitted events in bounded process memory are replayable"},
		"action.tools":                   {Level: protocol.SupportDegraded, Reason: "only pinned command, file-change, and MCP item families are normalized"},
		"action.tools.execute":           {Level: protocol.SupportDegraded, Reason: "only pinned command, file-change, and MCP item families are normalized"},
		"action.permissions":             {Level: protocol.SupportNative, Reason: "command and file-change reverse approvals are correlated and round-trip once"},
		"user_input":                     {Level: protocol.SupportDegraded, Reason: "Codex option questions normalize to OXAP single-choice input"},
		protocol.FeatureOpenReopen:       {Level: protocol.SupportNative, Reason: "thread/resume reloads the thread the session's binding names and reports the model it resumed under"},
		protocol.FeatureSessionReasoning: {Level: protocol.SupportNative, Modes: []string{protocol.ModeSessionOpen, protocol.ModeSessionLive}, Reason: "thread/start's config sets model_reasoning_effort, and a live change rides the next turn/start's effort, which Codex keeps for the turns after it; off is Codex's none"},
		protocol.FeatureSessionCompact:   {Level: protocol.SupportDegraded, Reason: "thread/compact/start takes only a thread id. Focus requires consent to ignore it and continue is unsupported."},
		protocol.FeatureRunCompaction:    {Level: protocol.SupportNative, Reason: "requested and automatic context compactions"},
		protocol.FeatureCompactionPolicy: {Level: protocol.SupportNative, Modes: []string{protocol.ModeSessionOpen}, Reason: "thread/start's config sets model_auto_compact_token_limit for tokens; Codex has no off, and its share applies only at a turn's end, so both are refused"},
	}
}

type MCPSource struct {
	ID          string            `json:"-"`
	URL         string            `json:"url"`
	HTTPHeaders map[string]string `json:"http_headers,omitempty"`
}

func (implementation *Adapter) Open(ctx context.Context, request adapter.OpenRequest) (adapter.Session, error) {
	return implementation.OpenWithSources(ctx, request, nil)
}

func (implementation *Adapter) OpenWithSources(ctx context.Context, request adapter.OpenRequest, sources []MCPSource) (adapter.Session, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}

	if err := adapter.RefuseUnadvertisedToolSources(request); err != nil {
		return nil, err
	}

	if err := adapter.RefuseUnadvertisedTools(request); err != nil {
		return nil, err
	}
	descriptor, err := implementation.Probe(ctx)
	if err != nil {
		return nil, err
	}
	if err := adapter.RefuseUnadvertisedSettings(request, descriptor.Capabilities); err != nil {
		return nil, err
	}
	settings, err := codexSettings(request)
	if err != nil {
		return nil, err
	}

	var publicSources []protocol.ToolSourceDescriptor
	if len(sources) != 0 {
		servers := make(map[string]MCPSource, len(sources))
		publicSources = make([]protocol.ToolSourceDescriptor, 0, len(sources))
		for _, source := range sources {
			if _, exists := servers[source.ID]; exists || source.ID == "" || source.URL == "" {
				return nil, fmt.Errorf("%w: Codex MCP sources need unique IDs and URLs", adapter.ErrInvalidResolution)
			}
			source.HTTPHeaders = maps.Clone(source.HTTPHeaders)
			servers[source.ID] = source
			publicSources = append(publicSources, protocol.ToolSourceDescriptor{
				ID: source.ID, Kind: protocol.ToolSourceRemote, Protocol: "mcp", Endpoint: source.URL,
			})
		}
		if settings == nil {
			settings = make(map[string]any, 1)
		}
		settings["mcp_servers"] = servers
	}
	if request.Participant.ID == "" {
		return nil, adapter.ErrInvalidParticipant
	}
	client, err := implementation.config.Factory.Start(ctx)
	if err != nil {
		return nil, err
	}
	threadID := implementation.config.ResumeThreadID
	if request.Reopen {
		threadID = request.NativeSessionID
		if threadID == "" {
			_ = client.Close()
			return nil, &adapter.UnsupportedControlError{Feature: protocol.FeatureOpenReopen, Reason: adapter.ControlUnsatisfiable, Detail: "no Codex thread is bound to this session"}
		}
	}
	model := implementation.config.Model
	var nativeModel string
	level := request.ReasoningLevel
	var recovery *protocol.RecoveryMetadata
	start := native.ThreadStartParams{Model: implementation.config.Model, Cwd: implementation.config.WorkingDirectory, ApprovalPolicy: implementation.config.ApprovalPolicy, Sandbox: implementation.config.Sandbox, Config: settings}
	resume := native.ThreadResumeParams{ThreadID: threadID, Cwd: start.Cwd, ApprovalPolicy: start.ApprovalPolicy, Sandbox: start.Sandbox, Config: settings}
	var selection toolSelection
	skillDirectory := start.Cwd
	if request.Message != nil && threadID == "" {
		if err := selection.prepareOpen(ctx, implementation.config.Factory, start, request.Message.Submit(request.SessionID)); err != nil {
			_ = client.Close()
			return nil, err
		}
		start.Config, err = policyConfig(ctx, client, start.Cwd, settings, selection.disabled)
		if err == nil {
			start.Config, err = skillConfig(ctx, client, start.Cwd, start.Config, selection.skills)
		}
		if err != nil {
			_ = client.Close()
			return nil, err
		}
	}
	if threadID == "" {
		var response native.ThreadStartResponse
		if err := client.Call(ctx, native.MethodThreadStart, start, &response); err != nil {
			_ = client.Close()
			if len(sources) != 0 {
				return nil, errors.New("Codex thread/start failed with attached MCP sources")
			}
			return nil, fmt.Errorf("start Codex thread: %w", err)
		}
		threadID = response.Thread.ID
		nativeModel = response.Model
		if response.Cwd != "" {
			skillDirectory = response.Cwd
		}
		if threadID == "" {
			_ = client.Close()
			return nil, fmt.Errorf("%w: thread/start returned no thread id", ErrNativeProtocol)
		}
	} else {
		var response native.ThreadResumeResponse
		if err := client.Call(ctx, native.MethodThreadResume, resume, &response); err != nil {
			_ = client.Close()
			var remote *rpc.RemoteError
			if len(sources) != 0 {
				const detail = "Codex thread/resume failed with attached MCP sources"
				if request.Reopen && errors.As(err, &remote) {
					return nil, &adapter.UnsupportedControlError{Feature: protocol.FeatureOpenReopen, Reason: adapter.ControlUnsatisfiable, Detail: detail}
				}
				return nil, errors.New(detail)
			}
			if request.Reopen && errors.As(err, &remote) {
				return nil, &adapter.UnsupportedControlError{Feature: protocol.FeatureOpenReopen, Reason: adapter.ControlUnsatisfiable, Detail: "Codex could not load the bound thread: " + err.Error()}
			}
			return nil, fmt.Errorf("resume Codex thread: %w", err)
		}
		if response.Thread.ID == "" || response.Thread.ID != threadID {
			_ = client.Close()
			return nil, fmt.Errorf("%w: thread/resume returned unexpected thread id %q", ErrNativeProtocol, response.Thread.ID)
		}
		if err := confirmsHostPermissions(resume, response); err != nil {
			_ = client.Close()
			if request.Reopen {
				return nil, &adapter.UnsupportedControlError{Feature: protocol.FeatureOpenReopen, Reason: adapter.ControlUnsatisfiable, Detail: err.Error()}
			}
			return nil, fmt.Errorf("resume Codex thread: %w", err)
		}
		if response.Cwd != "" {
			skillDirectory = response.Cwd
		}
		if response.Model != "" {
			model = response.Model
		}
		if level == "" {
			level = oxapLevel(response.ReasoningEffort)
		}
		if request.Reopen {
			recovery = &protocol.RecoveryMetadata{Recovered: true}
		}
	}
	sessionID := request.SessionID
	if sessionID == "" {
		sessionID = protocol.SessionID(implementation.ids.NewID("session"))
	}
	now := implementation.clock.Now().UnixMilli()
	frameLimit := implementation.config.FrameLimit
	if frameLimit <= 0 {
		frameLimit = rpc.DefaultFrameLimit
	}
	currentModel := model
	if currentModel == "" {
		currentModel = nativeModel
	}
	session := &session{
		client: client, clock: implementation.clock, ids: implementation.ids,
		capacity: implementation.config.JournalCapacity, participant: request.Participant.ID,
		threadID: threadID, skillDirectory: skillDirectory, model: model, images: implementation.images,
		frameLimit: frameLimit, revision: descriptor.CapabilityRevision,
		state: protocol.SessionState{SessionID: sessionID, Status: protocol.SessionIdle, CurrentModelID: currentModel, UpdatedAtMS: now, Recovery: recovery, ReasoningLevel: level, CompactionPolicy: request.CompactionPolicy, Sources: publicSources},
		runs:  make(map[protocol.RunID]*runState), turns: make(map[string]protocol.RunID),
		items: make(map[string]itemBinding), interactions: make(map[protocol.InteractionID]*interactionBinding), stop: make(chan struct{}),
	}
	resume.ThreadID = threadID
	session.threadResume = resume
	session.selection = selection
	session.selection.loaded = true
	session.selection.completedTurn = recovery != nil || resume.ThreadID == implementation.config.ResumeThreadID
	go session.dispatch()
	return session, nil
}

func codexSettings(request adapter.OpenRequest) (map[string]any, error) {
	settings := map[string]any{}
	if request.ReasoningLevel != "" {
		settings["model_reasoning_effort"] = codexEffort(request.ReasoningLevel)
	}
	if policy := request.CompactionPolicy; policy != nil {
		switch policy.Kind {
		case protocol.CompactionAuto:
		case protocol.CompactionTokens:
			settings["model_auto_compact_token_limit"] = policy.Tokens
		default:
			return nil, &adapter.UnsupportedControlError{Feature: protocol.FeatureCompactionPolicy, Reason: adapter.ControlUnsatisfiable, Field: "compaction_policy", Detail: "Codex takes a token limit only; it has no off, and its share applies only at a turn's end"}
		}
	}
	if len(settings) == 0 {
		return nil, nil
	}
	return settings, nil
}

func codexEffort(level protocol.ReasoningLevel) string {
	if level == protocol.ReasoningOff {
		return "none"
	}
	return string(level)
}

func oxapLevel(effort string) protocol.ReasoningLevel {
	switch level := protocol.ReasoningLevel(effort); level {
	case "none":
		return protocol.ReasoningOff
	case protocol.ReasoningMinimal, protocol.ReasoningLow, protocol.ReasoningMedium, protocol.ReasoningHigh, protocol.ReasoningXHigh, protocol.ReasoningMax, protocol.ReasoningUltra:
		return level
	}
	return ""
}

type systemClock struct{}

func (systemClock) Now() time.Time { return time.Now() }

type sequenceIDs struct{ next atomic.Uint64 }

func (generator *sequenceIDs) NewID(kind string) string {
	return fmt.Sprintf("%s-%d", kind, generator.next.Add(1))
}

var _ adapter.Adapter = (*Adapter)(nil)
