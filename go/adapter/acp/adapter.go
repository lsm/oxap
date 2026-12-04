package acp

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"github.com/lsm/oxap/harnesses"
	"maps"
	"path/filepath"
	"strings"
	"sync/atomic"
	"time"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/acp/internal/native"
	"github.com/lsm/oxap/go/adapter/acp/internal/rpc"
	"github.com/lsm/oxap/go/protocol"
)

var (
	pin                = harnesses.Current("acp")
	PinnedVersion      = pin.EndpointVersion
	CapabilityRevision = pin.CapabilityRevision
	CorpusDirectory    = pin.Corpus
	SchemaVersion      = strings.TrimPrefix(pin.Component("agent-client-protocol-schema").Version, "schema-v")
)

const nativeLinkPrefix = "acp://sessions/"

const (
	endpointID             = "acp.v1"
	ACPVersion             = 1
	clientVersion          = "0.1"
	defaultJournalCapacity = 256
)

var (
	ErrNativeProtocol   = errors.New("acp adapter: invalid native protocol observation")
	ErrUnsupportedInput = errors.New("acp adapter: unsupported input")
)

type Client interface {
	Call(context.Context, string, any, any) error
	CallStarted(context.Context, string, any, any, chan<- error) error
	Notify(context.Context, string, any) error
	Requests() <-chan *rpc.IncomingRequest
	Notifications() <-chan rpc.NotificationMessage
	Inbound() <-chan rpc.InboundMessage
	Done() <-chan struct{}
	Err() error
	Close() error
}
type ClientFactory interface {
	Start(context.Context) (Client, rpc.InitializeResponse, error)
}
type ClientFactoryFunc func(context.Context) (Client, rpc.InitializeResponse, error)

func (f ClientFactoryFunc) Start(ctx context.Context) (Client, rpc.InitializeResponse, error) {
	return f(ctx)
}

type Config struct {
	AbortActiveOnClose bool

	Factory          ClientFactory
	Executable       string
	Args             []string
	Environment      []string
	WorkingDirectory string
	MCPServers       []native.MCPServer
	SessionConfig    map[string]string
	Clock            base.Clock
	IDs              base.IDGenerator
	JournalCapacity  int
	FrameLimit       int
	QueueCapacity    int
	ShutdownTimeout  time.Duration
}
type Adapter struct {
	config Config
	clock  base.Clock
	ids    base.IDGenerator
}

type (
	MCPServer   = native.MCPServer
	EnvVariable = native.EnvVariable
)

func New(config Config) (*Adapter, error) {
	config.SessionConfig = maps.Clone(config.SessionConfig)
	if config.Factory == nil && config.Executable == "" {
		return nil, errors.New("acp adapter: factory or executable is required")
	}
	if config.WorkingDirectory == "" || !filepath.IsAbs(config.WorkingDirectory) {
		return nil, errors.New("acp adapter: absolute working directory is required")
	}

	seen := make(map[string]bool, len(config.MCPServers))
	for _, configured := range config.MCPServers {
		if configured.Name == "" {
			return nil, errors.New("acp adapter: a configured MCP server needs a name")
		}
		if seen[configured.Name] {
			return nil, fmt.Errorf("acp adapter: MCP server %q is configured twice", configured.Name)
		}
		seen[configured.Name] = true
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
	if config.Factory == nil {
		pc := rpc.ProcessConfig{Path: config.Executable, Args: config.Args, Env: config.Environment, Dir: config.WorkingDirectory, FrameLimit: config.FrameLimit, QueueCapacity: config.QueueCapacity, ShutdownTimeout: config.ShutdownTimeout, ProtocolVersion: ACPVersion, ClientCapabilities: rpc.ClientCapabilities{}, ClientInfo: &rpc.Implementation{Name: "open-agent-protocol", Version: clientVersion}}
		config.Factory = ClientFactoryFunc(func(ctx context.Context) (Client, rpc.InitializeResponse, error) {
			p, err := rpc.Start(ctx, pc)
			if err != nil {
				return nil, rpc.InitializeResponse{}, err
			}
			return &processClient{p}, p.Initialize, nil
		})
	}
	return &Adapter{config: config, clock: config.Clock, ids: config.IDs}, nil
}

type processClient struct{ *rpc.Process }

func (c *processClient) Call(ctx context.Context, m string, p, r any) error {
	return c.Client.Call(ctx, m, p, r)
}
func (c *processClient) CallStarted(ctx context.Context, m string, p, r any, started chan<- error) error {
	return c.Client.CallStarted(ctx, m, p, r, started)
}
func (c *processClient) Notify(ctx context.Context, m string, p any) error {
	return c.Client.Notify(ctx, m, p)
}
func (c *processClient) Requests() <-chan *rpc.IncomingRequest { return c.Client.Requests() }
func (c *processClient) Notifications() <-chan rpc.NotificationMessage {
	return c.Client.Notifications()
}
func (c *processClient) Inbound() <-chan rpc.InboundMessage { return c.Client.Inbound() }
func (c *processClient) Done() <-chan struct{}              { return c.Client.Done() }
func (c *processClient) Err() error                         { return c.Client.Err() }
func (c *processClient) Close() error {
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	return c.Process.Close(ctx)
}

var attachSupport = protocol.FeatureSupport{
	Level: protocol.SupportNative, Modes: []string{protocol.ModeSessionOpen},
	Limits: map[string]json.RawMessage{protocol.LimitTransports: json.RawMessage(`["process"]`)},
	Reason: "session/new carries the MCP server array; stdio descriptors only at this pin",
}

func (a *Adapter) NativeLink(nativeID string) string {
	var link strings.Builder
	link.WriteString(nativeLinkPrefix)
	segment := nativeID == "." || nativeID == ".."
	for _, b := range []byte(nativeID) {
		if !segment && b == '.' || 'A' <= b && b <= 'Z' || 'a' <= b && b <= 'z' || '0' <= b && b <= '9' || b == '-' || b == '_' || b == '~' {
			link.WriteByte(b)
			continue
		}
		fmt.Fprintf(&link, "%%%02X", b)
	}
	return link.String()
}

func (a *Adapter) Probe(ctx context.Context) (base.Descriptor, error) {
	if err := ctx.Err(); err != nil {
		return base.Descriptor{}, err
	}
	features := map[string]protocol.FeatureSupport{
		"protocol.initialize":              {Level: protocol.SupportEmulated, Reason: "ACP initialize is normalized into the OXAP adapter boundary"},
		"capabilities":                     {Level: protocol.SupportEmulated, Reason: "effective support is synthesized conservatively from stable ACP v1 and adapter policy"},
		"session.open":                     {Level: protocol.SupportNative},
		protocol.FeatureOpenReopen:         {Level: protocol.SupportNative, Reason: reopenSupportReason},
		"session.state":                    {Level: protocol.SupportEmulated, Reason: "adapter-owned projection"},
		protocol.FeatureModelsList:         {Level: protocol.SupportDegraded, Reason: "the values of the agent's configOption whose category is model, with its currentValue as the current model; the category is a UI hint and the list carries no provider, context window or pricing; an agent that reports none refuses"},
		protocol.FeatureSessionModelSwitch: {Level: protocol.SupportDegraded, Reason: "session/set_config_option on the agent's model option with a value it lists, confirmed in the returned option list; the category is a UI hint, so which model then runs is the agent's word; an agent that reports none refuses"},
		protocol.FeatureSessionReasoning:   {Level: protocol.SupportEmulated, Modes: []string{protocol.ModeSessionOpen}, Reason: "session/set_config_option on the agent's thought_level option, matched by value or name and confirmed in the returned option list; an agent that offers none refuses every level"},
		protocol.FeatureCompactionPolicy:   {Level: protocol.SupportUnavailable, Reason: "ACP has no compaction setting; an agent's own threshold is its configuration"},
		"session.message.submit":           {Level: protocol.SupportEmulated, Reason: "admission is synthesized after the prompt request is written"},
		"session.message.delivery.auto":    {Level: protocol.SupportEmulated, Reason: "auto is normalized to start"},
		"run.streaming":                    {Level: protocol.SupportNative}, "run.status": {Level: protocol.SupportEmulated},
		"run.cancel":                      {Level: protocol.SupportDegraded, Reason: "ACP cancellation is an unacknowledged session notification; prompt settlement is authoritative"},
		"run.resume":                      {Level: protocol.SupportDegraded, Reason: "canonical replay is bounded process memory only"},
		"run.reconciliation":              {Level: protocol.SupportEmulated, Reason: "state is adapter-owned"},
		"run.replay":                      {Level: protocol.SupportDegraded, Reason: "bounded process-memory journal; gaps are explicit"},
		"action.tools":                    {Level: protocol.SupportDegraded, Reason: "observed ACP presentation tool calls only; no catalog"},
		protocol.FeatureToolSourcesAttach: attachSupport,
		"action.tools.execute":            {Level: protocol.SupportDegraded, Reason: "observed tool lifecycle is normalized"},
		"action.permissions":              {Level: protocol.SupportNative, Reason: "ACP permission choice semantics with synthesized portable identity"},
	}
	return base.Descriptor{Capabilities: protocol.CapabilityDescriptor{Endpoint: protocol.EndpointDescriptor{ID: endpointID, Name: "ACP v1 Adapter", Version: PinnedVersion, Adapter: "acp-v1-stdio"}, ProtocolVersions: []string{protocol.Version}, Profiles: []string{protocol.Profile}, Features: features, Sources: a.configuredSources()}, CapabilityRevision: CapabilityRevision, Journal: base.JournalDescriptor{Scope: "session", Persistence: "process_memory", Replay: protocol.SupportDegraded, Capacity: a.config.JournalCapacity}, MaxActiveRunsPerSession: 1, InteractiveGates: true, CancellationTarget: "run", CancellationImplementation: "native_session_notification"}, nil
}

func (a *Adapter) Open(ctx context.Context, req base.OpenRequest) (base.Session, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}

	if req.Participant.ID == "" {
		return nil, base.ErrInvalidParticipant
	}

	if req.Reopen && req.NativeSessionID == "" {
		return nil, reopenRefusal("the binding names no ACP session")
	}
	attached, err := a.attachToolSources(req)
	if err != nil {
		return nil, err
	}
	descriptor, err := a.Probe(ctx)
	if err != nil {
		return nil, err
	}
	if err := base.RefuseUnadvertisedSettings(req, descriptor.Capabilities); err != nil {
		return nil, err
	}
	client, initialized, err := a.config.Factory.Start(ctx)
	if err != nil {
		return nil, err
	}
	if initialized.ProtocolVersion != ACPVersion || initialized.AgentCapabilities == nil {
		_ = client.Close()
		return nil, fmt.Errorf("%w: initialize selected version %d or omitted capabilities", ErrNativeProtocol, initialized.ProtocolVersion)
	}

	mcpServers := append([]native.MCPServer{}, a.config.MCPServers...)
	mcpServers = append(mcpServers, attached...)
	var opened native.SessionNewResult
	if req.Reopen {
		method := reopenMethod(initialized.AgentCapabilities)
		if method == "" {
			_ = client.Close()
			return nil, reopenRefusal("the ACP agent advertises neither loadSession nor sessionCapabilities.resume")
		}
		opened.SessionID = req.NativeSessionID
		if err := callReopen(ctx, client, method, native.SessionReopenParams{SessionID: req.NativeSessionID, Cwd: a.config.WorkingDirectory, MCPServers: mcpServers}, &opened); err != nil {
			_ = client.Close()
			if ctx.Err() != nil {
				return nil, ctx.Err()
			}
			return nil, reopenRefusal("the ACP agent could not load the bound session: " + err.Error())
		}
		if opened.SessionID != req.NativeSessionID {
			_ = client.Close()
			return nil, reopenRefusal("the ACP agent returned a different session id")
		}
	} else if err := client.Call(ctx, native.MethodSessionNew, native.SessionNewParams{Cwd: a.config.WorkingDirectory, MCPServers: mcpServers}, &opened); err != nil {
		_ = client.Close()
		return nil, fmt.Errorf("create ACP session: %w", err)
	}
	if opened.SessionID == "" {
		_ = client.Close()
		return nil, fmt.Errorf("%w: session/new returned no session id", ErrNativeProtocol)
	}
	setter := openingClient{client}
	if err := configureSession(ctx, setter, &opened, a.config.SessionConfig); err != nil {
		_ = client.Close()
		return nil, err
	}
	if req.ReasoningLevel != "" {
		if err := setThoughtLevel(ctx, setter, &opened, req.ReasoningLevel); err != nil {
			_ = client.Close()
			return nil, err
		}
	}
	if err := confirmSessionConfig(opened.ConfigOptions, a.config.SessionConfig); err != nil {
		_ = client.Close()
		return nil, err
	}
	id := req.SessionID
	if id == "" {
		id = protocol.SessionID(a.ids.NewID("session"))
	}
	now := a.clock.Now().UnixMilli()
	s := &session{client: client, inbound: client.Inbound(), clock: a.clock, ids: a.ids, capacity: a.config.JournalCapacity, nativeID: opened.SessionID, participant: req.Participant.ID, abortActiveOnClose: a.config.AbortActiveOnClose, shutdownTimeout: a.config.ShutdownTimeout, state: protocol.SessionState{SessionID: id, Status: protocol.SessionIdle, UpdatedAtMS: now, Sources: a.sessionSources(req.ToolSources), ReasoningLevel: req.ReasoningLevel}, runs: map[protocol.RunID]*runState{}, tools: map[string]*toolState{}, interactions: map[protocol.InteractionID]*permissionState{}, stop: make(chan struct{})}
	if req.Reopen || len(a.config.SessionConfig) > 0 {
		s.state.CurrentModelID, s.state.ReasoningLevel = resumedSettings(opened.ConfigOptions)
	}
	s.recordModels(opened.ConfigOptions)
	if req.ReasoningLevel != "" {
		s.state.ReasoningLevel = req.ReasoningLevel
	}
	if req.Reopen {
		s.state.Recovery = &protocol.RecoveryMetadata{Recovered: true, Reason: reopenReason}
		s.reopened = true
	}
	go s.dispatch()
	return s, nil
}

func setThoughtLevel(ctx context.Context, client Client, opened *native.SessionNewResult, level protocol.ReasoningLevel) error {
	refuse := func(detail string) error {
		return &base.UnsupportedControlError{Feature: protocol.FeatureSessionReasoning, Reason: base.ControlUnsatisfiable, Field: "reasoning_level", Detail: detail}
	}
	for _, option := range opened.ConfigOptions {
		if option.Category != native.CategoryThoughtLevel {
			continue
		}
		for _, value := range option.Values() {
			if !strings.EqualFold(value.Value, string(level)) && !strings.EqualFold(value.Name, string(level)) {
				continue
			}
			var set native.SetConfigOptionResult
			if err := client.Call(ctx, native.MethodSessionSetConfigOption, native.SetConfigOptionParams{SessionID: opened.SessionID, ConfigID: option.ID, Value: value.Value}, &set); err != nil {
				return refuse("the agent refused its thought_level option: " + err.Error())
			}
			for _, confirmed := range set.ConfigOptions {
				if confirmed.ID == option.ID && confirmed.CurrentValue == value.Value {
					opened.ConfigOptions = set.ConfigOptions
					return nil
				}
			}
			return refuse("the agent did not confirm its thought_level option")
		}
		return refuse("the agent's thought_level option offers no value named " + string(level))
	}
	return refuse("the agent offers no thought_level option")
}

func (a *Adapter) attachToolSources(request base.OpenRequest) ([]native.MCPServer, error) {

	if err := base.RefuseUnadvertisedToolSources(request, attachSupport); err != nil {
		return nil, err
	}

	if err := base.RefuseUnadvertisedTools(request); err != nil {
		return nil, err
	}
	attachments := request.ToolSources
	if len(attachments) == 0 {
		return nil, nil
	}
	allowlist := make(map[string]string, len(a.config.Environment))
	for _, entry := range a.config.Environment {
		if name, value, ok := strings.Cut(entry, "="); ok {
			allowlist[name] = value
		}
	}

	seen := make(map[string]bool, len(a.config.MCPServers)+len(attachments))
	for _, configured := range a.config.MCPServers {
		seen[configured.Name] = true
	}
	servers := make([]native.MCPServer, 0, len(attachments))
	for _, attachment := range attachments {

		if attachment.ID == "" {
			return nil, &base.UnsupportedControlError{
				Feature: protocol.FeatureToolSourcesAttach, Reason: base.ControlUnsatisfiable,
				Detail: "an attachment needs an id",
			}
		}
		if seen[attachment.ID] {
			return nil, &base.UnsupportedControlError{
				Feature: protocol.FeatureToolSourcesAttach, Reason: base.ControlUnsatisfiable,
				Source: attachment.ID, Detail: "the id already names a configured or attached MCP server",
			}
		}
		seen[attachment.ID] = true
		if attachment.Kind != protocol.ToolSourceProcess {
			return nil, &base.UnsupportedControlError{
				Feature: protocol.FeatureToolSourcesAttach, Reason: base.ControlUnsatisfiable,
				Source: attachment.ID, Detail: "ACP v1 accepts stdio MCP descriptors only at this pin",
			}
		}
		if name := base.DuplicateEnvironmentName(attachment.Environment); name != "" {

			return nil, &base.UnsupportedControlError{
				Feature: protocol.FeatureToolSourcesAttach, Reason: base.ControlUnsatisfiable,
				Source: attachment.ID, Detail: "environment names " + name + " twice",
			}
		}
		if attachment.Command == "" {

			return nil, fmt.Errorf("%w: tool source %q declares a process source with no command", base.ErrInvalidResolution, attachment.ID)
		}
		server := native.MCPServer{Name: attachment.ID, Command: attachment.Command, Args: attachment.Args}
		for _, entry := range attachment.Environment {
			name, value, literal := strings.Cut(entry, "=")
			if literal {
				server.Env = append(server.Env, native.EnvVariable{Name: name, Value: value})
				continue
			}
			if resolved, ok := allowlist[name]; ok {
				server.Env = append(server.Env, native.EnvVariable{Name: name, Value: resolved})
			}
		}
		servers = append(servers, server)
	}
	return servers, nil
}

func (a *Adapter) configuredSources() []protocol.ToolSourceDescriptor {
	if len(a.config.MCPServers) == 0 {
		return nil
	}
	sources := make([]protocol.ToolSourceDescriptor, 0, len(a.config.MCPServers))
	for _, configured := range a.config.MCPServers {
		sources = append(sources, protocol.ToolSourceDescriptor{
			ID: configured.Name, Kind: protocol.ToolSourceProcess, Protocol: protocol.ToolSourceMCP,
		})
	}
	return sources
}

func (a *Adapter) sessionSources(attachments []protocol.ToolSourceAttachment) []protocol.ToolSourceDescriptor {
	configured := a.configuredSources()
	attached := attachedSources(attachments)
	if len(configured) == 0 {
		return attached
	}
	return append(configured, attached...)
}

func attachedSources(attachments []protocol.ToolSourceAttachment) []protocol.ToolSourceDescriptor {
	if len(attachments) == 0 {
		return nil
	}
	sources := make([]protocol.ToolSourceDescriptor, 0, len(attachments))
	for _, attachment := range attachments {
		sources = append(sources, attachment.Descriptor())
	}
	return sources
}

type systemClock struct{}

func (systemClock) Now() time.Time { return time.Now() }

type sequenceIDs struct{ next atomic.Uint64 }

func (g *sequenceIDs) NewID(kind string) string  { return fmt.Sprintf("%s-%d", kind, g.next.Add(1)) }
func rawClone(v json.RawMessage) json.RawMessage { return append(json.RawMessage(nil), v...) }

var _ base.Adapter = (*Adapter)(nil)
