package claude

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"github.com/lsm/oxap/harnesses"
	"net/url"
	"slices"
	"strings"
	"sync/atomic"
	"time"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/claude/internal/native"
	"github.com/lsm/oxap/go/adapter/claude/internal/rpc"
	"github.com/lsm/oxap/go/adapter/internal/journal"
	"github.com/lsm/oxap/go/protocol"
)

var (
	pin                = harnesses.Current("claude-code")
	PinnedVersion      = pin.EndpointVersion
	CapabilityRevision = pin.CapabilityRevision
	CorpusDirectory    = pin.Corpus
)

const (
	endpointID             = "claude-code.cli"
	defaultJournalCapacity = 256
	initializeTimeout      = 60 * time.Second
)

func endpointTools() []protocol.ToolDefinition { return nil }

func endpointSources() []protocol.ToolSourceDescriptor {
	return []protocol.ToolSourceDescriptor{
		{ID: nativeToolSource, Kind: protocol.ToolSourceNative, DisplayName: "Claude Code built-in tools"},
	}
}

var ErrNativeProtocol = errors.New("claude adapter: invalid native protocol observation")

type Client interface {
	Call(ctx context.Context, request any, result any) error
	WriteUser(ctx context.Context, frame json.RawMessage) error
	Inbound() <-chan rpc.InboundMessage
	Done() <-chan struct{}
	Err() error
	Close() error
}

type ClientFactory interface {
	Start(context.Context) (Client, error)
}
type ClientFactoryFunc func(context.Context) (Client, error)

func (f ClientFactoryFunc) Start(ctx context.Context) (Client, error) { return f(ctx) }

type ProcessBridge interface {
	ClientHandle() Client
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

type ToolPosture struct {
	stated       bool
	unrestricted bool
	allowed      []string
}

func AllowTools(names ...string) ToolPosture {
	return ToolPosture{stated: true, allowed: append([]string(nil), names...)}
}

func UnrestrictedTools() ToolPosture {
	return ToolPosture{stated: true, unrestricted: true}
}

var ErrToolPostureUnstated = errors.New("claude: Config.Tools must state a posture: claude.AllowTools(names...) or claude.UnrestrictedTools()")

func (p ToolPosture) validate() error {
	if !p.stated {
		return ErrToolPostureUnstated
	}
	if !p.unrestricted && len(p.allowed) == 0 {
		return errors.New("claude: claude.AllowTools names no tool; name at least one, or state claude.UnrestrictedTools()")
	}
	for _, name := range p.allowed {
		if name == "" {
			return errors.New("claude: claude.AllowTools names an empty tool")
		}
		if toolOf(name) == "" {
			return fmt.Errorf("claude: claude.AllowTools rule %q names no tool", name)
		}
	}
	return nil
}

func (p ToolPosture) argv() []string {
	if p.unrestricted {
		return nil
	}
	var surface []string
	for _, rule := range p.allowed {
		if tool := toolOf(rule); !slices.Contains(surface, tool) {
			surface = append(surface, tool)
		}
	}
	return append([]string{"--tools", strings.Join(surface, ","), "--allowedTools"}, p.allowed...)
}

func toolOf(rule string) string {
	tool, _, _ := strings.Cut(rule, "(")
	return strings.TrimSpace(tool)
}

type Config struct {
	Factory          ClientFactory
	ProcessFactory   ProcessFactory
	Executable       string
	Args             []string
	Environment      []string
	Provider         *Provider
	Headers          []Header
	WorkingDirectory string
	Model            string
	Tools            ToolPosture
	ExpandPrompts    bool
	Clock            base.Clock
	IDs              base.IDGenerator
	JournalCapacity  int
	FrameLimit       int
	QueueCapacity    int
	ExitTimeout      time.Duration
}

type Adapter struct {
	config Config
	clock  base.Clock
	ids    base.IDGenerator

	initializeAtOpen bool
	processConfig    *rpc.ProcessConfig
}

func New(config Config) (*Adapter, error) {
	if config.Factory == nil && config.ProcessFactory == nil && config.Executable == "" {
		return nil, errors.New("claude adapter: factory or executable is required")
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
			return &rpcProcess{p}, nil
		})
	}
	initializeAtOpen := false
	var processConfig *rpc.ProcessConfig
	if config.Factory == nil {

		env, err := withProvider(config.Environment, config.Provider)
		if err != nil {
			return nil, err
		}
		env, err = withHeaders(env, config.Headers)
		if err != nil {
			return nil, err
		}
		if err := config.Tools.validate(); err != nil {
			return nil, err
		}
		argv := []string{
			"--output-format", "stream-json",
			"--verbose",
			"--input-format", "stream-json",
			"--system-prompt", "",
			"--include-partial-messages",
			"--permission-prompt-tool", "stdio",
			"--setting-sources=",
		}
		if config.Model != "" {
			argv = append(argv, "--model", config.Model)
		}
		argv = append(argv, config.Tools.argv()...)
		argv = append(argv, config.Args...)
		pc := rpc.ProcessConfig{Path: config.Executable, Args: argv, Dir: config.WorkingDirectory, Env: env, FrameLimit: config.FrameLimit, QueueCapacity: config.QueueCapacity, ExitTimeout: config.ExitTimeout}
		initializeAtOpen = true
		processConfig = &pc
		config.Factory = ClientFactoryFunc(func(ctx context.Context) (Client, error) {
			p, err := config.ProcessFactory.Start(ctx, pc)
			if err != nil {
				return nil, err
			}
			return &sessionClient{Client: p.ClientHandle(), bridge: p}, nil
		})
	}
	return &Adapter{config: config, clock: config.Clock, ids: config.IDs, initializeAtOpen: initializeAtOpen, processConfig: processConfig}, nil
}

type AuthMode string

const (
	AuthNone   AuthMode = "none"
	AuthAPIKey AuthMode = "api_key"
	AuthToken  AuthMode = "token"
)

type Provider struct {
	BaseURL string
	Auth    AuthMode
	Secret  string
}

const unauthenticatedKey = "oxap-unauthenticated"

var providerVariables = []string{"ANTHROPIC_BASE_URL", "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN"}

func withProvider(environment []string, provider *Provider) ([]string, error) {
	if provider == nil {
		return append([]string{}, environment...), nil
	}
	endpoint, err := url.Parse(provider.BaseURL)
	if err != nil || (endpoint.Scheme != "http" && endpoint.Scheme != "https") || endpoint.Host == "" || strings.ContainsAny(provider.BaseURL, "\r\n") {
		return nil, fmt.Errorf("claude adapter: provider base URL %q is not an http or https URL", provider.BaseURL)
	}
	if strings.ContainsAny(provider.Secret, "\r\n\x00") {
		return nil, errors.New("claude adapter: provider secret carries a line break or NUL")
	}
	var credential string
	switch provider.Auth {
	case AuthNone:
		if provider.Secret != "" {
			return nil, errors.New("claude adapter: a provider with auth none takes no secret")
		}
		credential = "ANTHROPIC_API_KEY=" + unauthenticatedKey
	case AuthAPIKey, AuthToken:
		if provider.Secret == "" {
			return nil, fmt.Errorf("claude adapter: a provider with auth %s needs a secret", provider.Auth)
		}
		variable := "ANTHROPIC_API_KEY="
		if provider.Auth == AuthToken {
			variable = "ANTHROPIC_AUTH_TOKEN="
		}
		credential = variable + provider.Secret
	default:
		return nil, fmt.Errorf("claude adapter: provider auth %q is not none, api_key or token", provider.Auth)
	}
	env := make([]string, 0, len(environment)+2)
	for _, entry := range environment {
		name, _, _ := strings.Cut(entry, "=")
		if !slices.Contains(providerVariables, name) {
			env = append(env, entry)
		}
	}
	return append(env, "ANTHROPIC_BASE_URL="+provider.BaseURL, credential), nil
}

type Header struct {
	Name  string
	Value string
}

const customHeadersVariable = "ANTHROPIC_CUSTOM_HEADERS"

func headerToken(name string) bool {
	if name == "" {
		return false
	}
	for _, r := range name {
		switch {
		case r >= 'a' && r <= 'z', r >= 'A' && r <= 'Z', r >= '0' && r <= '9':
		case strings.ContainsRune("!#$%&'*+-.^_`|~", r):
		default:
			return false
		}
	}
	return true
}

func withHeaders(environment []string, headers []Header) ([]string, error) {
	env := append([]string{}, environment...)
	if len(headers) == 0 {
		return env, nil
	}
	lines := make([]string, 0, len(headers))
	for _, header := range headers {
		if !headerToken(header.Name) || strings.ContainsAny(header.Value, "\r\n") {
			return nil, fmt.Errorf("claude adapter: header %q cannot be carried in %s", header.Name, customHeadersVariable)
		}
		lines = append(lines, header.Name+": "+header.Value)
	}
	joined := strings.Join(lines, "\n")
	for index, entry := range env {
		if existing, found := strings.CutPrefix(entry, customHeadersVariable+"="); found {
			if existing != "" {
				joined = existing + "\n" + joined
			}
			env[index] = customHeadersVariable + "=" + joined
			return env, nil
		}
	}
	return append(env, customHeadersVariable+"="+joined), nil
}

type rpcProcess struct{ *rpc.Process }

func (p *rpcProcess) ClientHandle() Client { return p.Client }

type sessionClient struct {
	Client
	bridge ProcessBridge
}

func (p *sessionClient) Done() <-chan struct{} { return p.bridge.Done() }
func (p *sessionClient) Err() error {
	if err := p.bridge.WaitError(); err != nil {
		return err
	}
	return p.Client.Err()
}
func (p *sessionClient) Close() error {
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	return p.bridge.Close(ctx)
}

func advertisedFeatures() map[string]protocol.FeatureSupport {
	return map[string]protocol.FeatureSupport{
		"protocol.initialize":            {Level: protocol.SupportEmulated, Reason: "initialize control exchange at open; no capability negotiation"},
		"capabilities":                   {Level: protocol.SupportEmulated, Reason: "conservative descriptor; per-turn system/init refresh recorded as evidence"},
		"session.open":                   {Level: protocol.SupportEmulated, Reason: "process spawn + initialize; CLI session UUID observed on frames"},
		protocol.FeatureOpenReopen:       {Level: protocol.SupportNative, Reason: "--resume reloads the bound conversation; get_settings reports the loader model and effort, not persisted configuration"},
		"session.state":                  {Level: protocol.SupportDegraded, Reason: "reducer-owned live projection"},
		protocol.FeatureSessionReasoning: {Level: protocol.SupportNative, Modes: []string{protocol.ModeSessionOpen, protocol.ModeSessionLive}, Reason: "apply_flag_settings sets effortLevel after initialize and again between runs; low through max, and the CLI has no off or minimal level, so those are refused"},
		protocol.FeatureCompactionPolicy: {Level: protocol.SupportEmulated, Modes: []string{protocol.ModeSessionOpen, protocol.ModeSessionLive}, Reason: "apply_flag_settings sets autoCompactEnabled and autoCompactWindow, at open and between runs; tokens is the window the CLI compacts within, and share is refused"},
		"session.message.submit":         {Level: protocol.SupportDegraded, Reason: "host-minted turn uuid correlated by the user_message_uuid echo"},
		protocol.FeatureContentImage:     {Level: protocol.SupportNative, Reason: "inline PNG, JPEG, GIF or WebP input as base64 image blocks of the user turn, up to 5 MiB of base64 an image and 6 MiB a submission; the configured model must read images"},
		"session.message.delivery.auto":  {Level: protocol.SupportDegraded, Reason: "accepted only when the CLI session is idle"},
		"session.message.delivery.queue": {Level: protocol.SupportUnavailable, Reason: "queued continuation turns are not exposed in v1"},
		"session.message.delivery.steer": {Level: protocol.SupportUnavailable, Reason: "shouldQuery/priority are unexercised"},
		protocol.FeatureRunCompaction:    {Level: protocol.SupportNative, Reason: "system/status compacting opens a compaction and the status carrying compact_result closes it, completed or failed with compact_error; the CLI does not say why it compacts, so the reason is threshold for an overflow too, and one still open at the terminal ends failed, or cancelled for a cancel"},
		"run.streaming":                  {Level: protocol.SupportNative, Reason: "stream_event deltas with --include-partial-messages always on"},
		"run.status":                     {Level: protocol.SupportEmulated},
		"run.cancel":                     {Level: protocol.SupportDegraded, Reason: "interrupt intent; settlement only via terminal_reason aborted_*"},
		"run.resume":                     {Level: protocol.SupportDegraded, Reason: "OXAP run resume replays the adapter journal; conversation reload uses session.open.reopen"},
		"run.replay":                     {Level: protocol.SupportDegraded, Reason: "bounded adapter journal; gaps are explicit and transcript persistence is not event replay"},
		"run.reconciliation":             {Level: protocol.SupportDegraded, Reason: "system/init and session state frames corroborate"},
		"action.tools":                   {Level: protocol.SupportDegraded, Reason: "tool_use/tool_result projection; started synthesized; tool_progress observed-only"},
		"action.tools.execute":           {Level: protocol.SupportUnavailable, Reason: "the CLI executes tools internally"},

		protocol.FeatureToolsProvide: {Level: protocol.SupportNative, Reason: "an SDK MCP server on the control channel lists the opener's tools for the session, and each tools/call waits for the opener's resolution", Limits: providedLimits()},
		protocol.FeatureToolsList:    {Level: protocol.SupportDegraded, Reason: "system/init republishes the tool and MCP server lists per turn; there is none before the first"},
		"action.permissions":         {Level: protocol.SupportNative, Reason: "can_use_tool reverse control requests"},
		"user_input":                 {Level: protocol.SupportNative, Reason: "permission gates over the control plane"},
		protocol.FeatureToolSelection: {
			Level: protocol.SupportEmulated, Scope: protocol.ScopeRun,
			Reason: "enforced per call: a PreToolUse hook, and the can_use_tool gate behind it, refuse an excluded tool before it runs and the call settles refused_by_policy; not retained past the run",
		},
	}
}

func (a *Adapter) Probe(ctx context.Context) (base.Descriptor, error) {
	if err := ctx.Err(); err != nil {
		return base.Descriptor{}, err
	}
	features := advertisedFeatures()
	return base.Descriptor{Capabilities: protocol.CapabilityDescriptor{Endpoint: protocol.EndpointDescriptor{ID: endpointID, Name: "Claude Code Adapter", Version: PinnedVersion, Adapter: "claude-code-stream-json"}, ProtocolVersions: []string{protocol.Version}, Profiles: []string{protocol.Profile}, Features: features, Tools: endpointTools(), Sources: endpointSources()}, CapabilityRevision: CapabilityRevision, Journal: base.JournalDescriptor{Scope: "session", Persistence: "process_memory", Replay: protocol.SupportDegraded, Capacity: a.config.JournalCapacity}, MaxActiveRunsPerSession: 1, InteractiveGates: true, CancellationTarget: "session", CancellationImplementation: "interrupt control request"}, nil
}

func (a *Adapter) Open(ctx context.Context, req base.OpenRequest) (base.Session, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}

	if err := base.RefuseUnadvertisedToolSources(req); err != nil {
		return nil, err
	}

	provided, err := admitProvided(req)
	if err != nil {
		return nil, err
	}
	if err := base.RefuseUnadvertisedSettings(req, protocol.CapabilityDescriptor{Features: advertisedFeatures()}); err != nil {
		return nil, err
	}
	flags, err := claudeFlags(req)
	if err != nil {
		return nil, err
	}
	client, nativeSessionID, err := a.start(ctx, req, provided)
	if err != nil {
		return nil, err
	}
	id := req.SessionID
	if id == "" {
		id = protocol.SessionID(a.ids.NewID("session"))
	}
	now := a.clock.Now().UnixMilli()
	s := &Session{client: client, clock: a.clock, ids: a.ids, journal: journal.New(a.config.JournalCapacity), expandPrompts: a.config.ExpandPrompts, participant: participant(req.Participant), provided: provided, state: protocol.SessionState{SessionID: id, Status: protocol.SessionIdle, CurrentModelID: a.config.Model, UpdatedAtMS: now, ReasoningLevel: req.ReasoningLevel, CompactionPolicy: req.CompactionPolicy}, runs: map[protocol.RunID]*runState{}, tools: map[string]*toolState{}, interactions: map[protocol.InteractionID]*gateState{}, policyDenied: map[string]bool{}, children: map[string]*childState{}, stop: make(chan struct{})}
	if nativeSessionID != "" {
		s.nativeSessionID = nativeSessionID
		encoded, _ := json.Marshal(nativeSessionID)
		s.state.Metadata = map[string]json.RawMessage{"claude_native_session_id": encoded}
	}
	if a.processConfig != nil {
		s.turnTag = turnTag()
	}
	go s.dispatch()
	if a.initializeAtOpen {

		initCtx, cancel := context.WithTimeout(ctx, initializeTimeout)
		defer cancel()
		if err := client.Call(initCtx, native.InitializeRequest{Subtype: native.ControlInitialize, Hooks: native.ToolSelectionHooks(), SDKMCPServers: providedServers(provided)}, &struct{}{}); err != nil {
			_ = s.Close(context.Background())
			if req.Reopen && ctx.Err() == nil {
				return nil, reopenRefusal("Claude Code could not load the bound conversation: " + err.Error())
			}
			return nil, fmt.Errorf("claude adapter: initialize exchange failed: %w", err)
		}
	}
	if len(flags) > 0 {
		flagCtx, cancel := context.WithTimeout(ctx, initializeTimeout)
		defer cancel()
		if err := client.Call(flagCtx, native.ApplyFlagSettingsRequest{Subtype: native.ControlApplyFlags, Settings: flags}, &struct{}{}); err != nil {
			_ = s.Close(context.Background())
			return nil, fmt.Errorf("claude adapter: apply_flag_settings failed: %w", err)
		}
	}
	if req.Reopen {
		if err := s.reopened(ctx, req.NativeSessionID); err != nil {
			_ = s.Close(context.Background())
			return nil, err
		}
	}
	return s, nil
}

func claudeFlags(req base.OpenRequest) (map[string]any, error) {
	return settingsFlags(req.ReasoningLevel, req.CompactionPolicy, false)
}

func settingsFlags(level protocol.ReasoningLevel, compaction *protocol.CompactionPolicy, live bool) (map[string]any, error) {
	flags := map[string]any{}
	switch level {
	case "":
	case protocol.ReasoningLow, protocol.ReasoningMedium, protocol.ReasoningHigh, protocol.ReasoningXHigh, protocol.ReasoningMax:
		flags["effortLevel"] = string(level)
	default:
		return nil, &base.UnsupportedControlError{Feature: protocol.FeatureSessionReasoning, Reason: base.ControlUnsatisfiable, Field: "reasoning_level", Detail: "Claude Code's effort levels are low through max"}
	}
	if policy := compaction; policy != nil {
		switch policy.Kind {
		case protocol.CompactionAuto:
			if live {
				flags["autoCompactEnabled"] = nil
				flags["autoCompactWindow"] = nil
			}
		case protocol.CompactionOff:
			flags["autoCompactEnabled"] = false
			if live {
				flags["autoCompactWindow"] = nil
			}
		case protocol.CompactionTokens:
			flags["autoCompactEnabled"] = true
			flags["autoCompactWindow"] = policy.Tokens
		default:
			return nil, &base.UnsupportedControlError{Feature: protocol.FeatureCompactionPolicy, Reason: base.ControlUnsatisfiable, Field: "compaction_policy", Detail: "Claude Code takes a token window, not a share"}
		}
	}
	return flags, nil
}

func participant(p protocol.Participant) protocol.ParticipantID {
	if p.ID != "" {
		return p.ID
	}
	return "user"
}

func turnTag() string {
	var bytes [8]byte
	_, _ = rand.Read(bytes[:])
	bytes[7] |= 1
	return hex.EncodeToString(bytes[:])
}

type systemClock struct{}

func (systemClock) Now() time.Time { return time.Now() }

type sequenceIDs struct{ next atomic.Uint64 }

func (g *sequenceIDs) NewID(kind string) string {
	return fmt.Sprintf("%s-%d", g.kindPrefix(kind), g.next.Add(1))
}

func (g *sequenceIDs) kindPrefix(kind string) string {
	safe := make([]byte, 0, len(kind))
	for _, char := range kind {
		switch {
		case char >= 'a' && char <= 'z', char >= 'A' && char <= 'Z', char >= '0' && char <= '9', char == '-':
			safe = append(safe, byte(char))
		default:
			safe = append(safe, '-')
		}
	}
	return string(safe)
}

var _ base.Adapter = (*Adapter)(nil)
