package serve

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"sort"
	"strings"
	"sync"

	base "github.com/lsm/oxap/go/adapter"
	"github.com/lsm/oxap/go/adapter/acp"
	"github.com/lsm/oxap/go/adapter/claude"
	"github.com/lsm/oxap/go/adapter/codex/appserver"
	"github.com/lsm/oxap/go/adapter/copilot"
	"github.com/lsm/oxap/go/adapter/deepseek"
	"github.com/lsm/oxap/go/adapter/hermes"
	"github.com/lsm/oxap/go/adapter/opencode"
	"github.com/lsm/oxap/go/adapter/pi"
	"github.com/lsm/oxap/go/protocol"
	"github.com/lsm/oxap/go/validation"
)

type configFile struct {
	Adapters map[string]adapterEntry `json:"adapters"`

	ToolSources map[string]toolSourceEntry `json:"tool_sources"`
}

type toolSourceEntry struct {
	Headers     json.RawMessage `json:"headers"`
	Auth        json.RawMessage `json:"auth"`
	Kind        string          `json:"kind"`
	DisplayName string          `json:"display_name"`
	Protocol    string          `json:"protocol"`
	Endpoint    string          `json:"endpoint"`
	Command     string          `json:"command"`
	Args        []string        `json:"args"`
	Environment []string        `json:"environment"`
}

type adapterEntry struct {
	Type             string   `json:"type"`
	Executable       string   `json:"executable"`
	Args             []string `json:"args"`
	Environment      []string `json:"environment"`
	WorkingDirectory string   `json:"working_directory"`
	AnyDirectory     bool     `json:"any_directory"`
	Model            string   `json:"model"`
	JournalCapacity  int      `json:"journal_capacity"`
	ids              base.IDGenerator
	rawMemory        bool

	AllowedTools      []string `json:"allowed_tools"`
	UnrestrictedTools bool     `json:"unrestricted_tools"`

	ApprovalPolicy string `json:"approval_policy"`
	Sandbox        string `json:"sandbox"`

	Provider  string `json:"provider"`
	MaxTokens *int64 `json:"max_tokens"`

	AgentConfig  json.RawMessage `json:"agent_config"`
	SystemPrompt string          `json:"system_prompt"`

	Endpoint string `json:"endpoint"`
	Agent    string `json:"agent"`
}

func unknownMember(data []byte, allowed []string) (string, error) {
	var members map[string]json.RawMessage
	if err := json.Unmarshal(data, &members); err != nil {
		return "", err
	}
	for _, name := range sortedKeys(members) {
		known := false
		for _, candidate := range allowed {
			if name == candidate {
				known = true
				break
			}
		}
		if !known {
			return name, nil
		}
	}
	return "", nil
}

var adapterMembers = []string{
	"type", "executable", "args", "environment", "working_directory", "model",
	"journal_capacity", "allowed_tools", "unrestricted_tools", "approval_policy",
	"sandbox", "provider", "max_tokens", "agent_config", "system_prompt", "endpoint", "agent",
	"any_directory",
}

var toolSourceMembers = []string{"kind", "display_name", "protocol", "endpoint", "command", "args", "environment", "headers", "auth"}

func (file *configFile) UnmarshalJSON(data []byte) error {
	if _, duplicate := validation.DuplicateKey(data); duplicate {
		return errors.New("config: not one JSON object: DuplicateField")
	}
	var top map[string]json.RawMessage
	if err := json.Unmarshal(data, &top); err != nil {
		return err
	}
	for _, name := range sortedKeys(top) {
		if name != "adapters" && name != "tool_sources" {
			return fmt.Errorf("config: the file: unknown field %q", name)
		}
	}
	if raw, ok := top["adapters"]; ok {
		var entries map[string]json.RawMessage
		if err := json.Unmarshal(raw, &entries); err != nil {
			return err
		}
		file.Adapters = make(map[string]adapterEntry, len(entries))
		for _, name := range sortedKeys(entries) {
			value := entries[name]
			unknown, err := unknownMember(value, adapterMembers)
			if err != nil {
				return err
			}
			if unknown != "" {
				return fmt.Errorf("config: adapter %q: unknown field %q", name, unknown)
			}
			var entry adapterEntry
			if err := json.Unmarshal(value, &entry); err != nil {
				return err
			}
			if entry.JournalCapacity < 0 {
				return fmt.Errorf("config: adapter %q: journal_capacity %d is negative; 0 keeps the default", name, entry.JournalCapacity)
			}
			file.Adapters[name] = entry
		}
	}
	if raw, ok := top["tool_sources"]; ok {
		var entries map[string]json.RawMessage
		if err := json.Unmarshal(raw, &entries); err != nil {
			return err
		}
		file.ToolSources = make(map[string]toolSourceEntry, len(entries))
		for _, name := range sortedKeys(entries) {
			value := entries[name]
			unknown, err := unknownMember(value, toolSourceMembers)
			if err != nil {
				return err
			}
			if unknown != "" {
				return fmt.Errorf("config: tool source %q: unknown field %q", name, unknown)
			}
			var entry toolSourceEntry
			if err := json.Unmarshal(value, &entry); err != nil {
				return err
			}
			file.ToolSources[name] = entry
		}
	}
	return nil
}

type Registry struct {
	adapters    map[string]base.Adapter
	directories map[string]string
	toolSources map[string]protocol.ToolSourceAttachment

	placeMu   sync.Mutex
	templates map[string]template
	placed    map[placeKey]base.Adapter
}

type template struct {
	entry   adapterEntry
	environ func(string) (string, bool)
}

type placeKey struct {
	name      string
	directory string
}

func (r *Registry) ServesAnyDirectory(name string) bool {
	r.placeMu.Lock()
	defer r.placeMu.Unlock()
	_, ok := r.templates[name]
	return ok
}

func (r *Registry) Place(name, directory string) (base.Adapter, string, error) {
	implementation, ok := r.adapters[name]
	if !ok {
		return nil, "", fmt.Errorf("serve: no adapter %q", name)
	}
	configured := r.directories[name]
	if directory == "" || directory == configured {
		return implementation, configured, nil
	}
	r.placeMu.Lock()
	defer r.placeMu.Unlock()
	shape, ok := r.templates[name]
	if !ok {
		return implementation, configured, nil
	}
	key := placeKey{name: name, directory: directory}
	if placed, ok := r.placed[key]; ok {
		return placed, directory, nil
	}
	entry := shape.entry
	entry.WorkingDirectory = directory
	placed, err := buildAdapter(name, entry, shape.environ)
	if err != nil {
		return nil, "", err
	}
	if r.placed == nil {
		r.placed = make(map[placeKey]base.Adapter)
	}
	r.placed[key] = placed
	return placed, directory, nil
}

func NewRegistry() *Registry {
	return &Registry{adapters: make(map[string]base.Adapter), directories: make(map[string]string), toolSources: make(map[string]protocol.ToolSourceAttachment)}
}

func (r *Registry) SetWorkingDirectory(name, directory string) {
	if r.directories == nil {
		r.directories = make(map[string]string)
	}
	if directory == "" {
		delete(r.directories, name)
		return
	}
	r.directories[name] = directory
}

func (r *Registry) WorkingDirectory(name string) string {
	return r.directories[name]
}

func (r *Registry) RegisterToolSource(id string, source protocol.ToolSourceAttachment) error {
	if id == "" {
		return errors.New("serve: tool source id is required")
	}
	if err := validateToolSource(id, source.Kind, source.Command, source.Environment); err != nil {
		return err
	}
	if _, exists := r.toolSources[id]; exists {
		return fmt.Errorf("serve: tool source %q is already registered", id)
	}
	source.ID = id
	r.toolSources[id] = source
	return nil
}

func validateToolSource(id, kind, command string, environment []string) error {
	if kind == "" {
		return fmt.Errorf("serve: tool source %q: kind is required", id)
	}
	if !protocol.IsToolSourceKind(kind) {
		return fmt.Errorf("serve: tool source %q: kind %q is not a tool source kind", id, kind)
	}
	if kind == protocol.ToolSourceProcess && command == "" {
		return fmt.Errorf("serve: tool source %q: a process source needs a command", id)
	}

	if name := base.DuplicateEnvironmentName(environment); name != "" {
		return fmt.Errorf("serve: tool source %q: environment names %q twice", id, name)
	}
	return nil
}

func (r *Registry) ToolSource(id string) (protocol.ToolSourceAttachment, bool) {
	source, ok := r.toolSources[id]
	return source, ok
}

func (r *Registry) ToolSourceNames() []string {
	names := make([]string, 0, len(r.toolSources))
	for name := range r.toolSources {
		names = append(names, name)
	}
	sort.Strings(names)
	return names
}

type RegistryOptions struct {
	IDs       base.IDGenerator
	RawMemory bool
}

func DefaultRegistry() (*Registry, error) {
	return DefaultRegistryWith(RegistryOptions{})
}

func DefaultRegistryWith(options RegistryOptions) (*Registry, error) {
	registry := NewRegistry()
	if err := registry.Register("memory", base.NewMemory(base.Config{IDs: options.IDs, Raw: options.RawMemory})); err != nil {
		return nil, err
	}
	return registry, nil
}

func (r *Registry) Register(name string, implementation base.Adapter) error {
	if name == "" {
		return errors.New("serve: adapter name is required")
	}
	if _, exists := r.adapters[name]; exists {
		return fmt.Errorf("serve: adapter %q is already registered", name)
	}
	r.adapters[name] = implementation
	return nil
}

func (r *Registry) Lookup(name string) (base.Adapter, bool) {
	implementation, ok := r.adapters[name]
	return implementation, ok
}

func (r *Registry) Names() []string {
	names := make([]string, 0, len(r.adapters))
	for name := range r.adapters {
		names = append(names, name)
	}
	sort.Strings(names)
	return names
}

func (r *Registry) adaptersLen() int { return len(r.adapters) }

func LoadRegistry(path string, environ func(string) (string, bool)) (*Registry, error) {
	return LoadRegistryWith(path, environ, RegistryOptions{})
}

func LoadRegistryWith(path string, environ func(string) (string, bool), options RegistryOptions) (*Registry, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, fmt.Errorf("serve: read config: %w", err)
	}
	decoder := json.NewDecoder(bytes.NewReader(data))
	decoder.DisallowUnknownFields()
	var file configFile
	if err := decoder.Decode(&file); err != nil {
		return nil, fmt.Errorf("serve: parse config %s: %w", path, err)
	}
	if decoder.More() {
		return nil, fmt.Errorf("serve: parse config %s: trailing data after the registry object", path)
	}
	registry := NewRegistry()
	for _, name := range sortedKeys(file.Adapters) {
		entry := file.Adapters[name]
		entry.ids = options.IDs
		entry.rawMemory = options.RawMemory
		file.Adapters[name] = entry
		implementation, err := buildAdapter(name, entry, environ)
		if err != nil {
			return nil, err
		}
		if err := registry.Register(name, implementation); err != nil {
			return nil, err
		}
		registry.SetWorkingDirectory(name, file.Adapters[name].WorkingDirectory)
		if file.Adapters[name].AnyDirectory {
			if registry.templates == nil {
				registry.templates = make(map[string]template)
			}
			registry.templates[name] = template{entry: file.Adapters[name], environ: environ}
		}
	}
	for _, id := range sortedKeys(file.ToolSources) {
		entry := file.ToolSources[id]

		if err := validateToolSource(id, entry.Kind, entry.Command, entry.Environment); err != nil {
			return nil, err
		}
		environment, err := resolveToolSourceEnvironment(entry.Environment, environ)
		if err != nil {
			return nil, fmt.Errorf("serve: tool source %q: %w", id, err)
		}
		source := protocol.ToolSourceAttachment{
			ID: id, Kind: entry.Kind, DisplayName: entry.DisplayName, Protocol: entry.Protocol,
			Endpoint: entry.Endpoint, Command: entry.Command, Args: entry.Args, Environment: environment,
		}
		if err := registry.RegisterToolSource(id, source); err != nil {
			return nil, err
		}
	}
	return registry, nil
}

func sortedKeys[K ~string, V any](mapping map[K]V) []string {
	keys := make([]string, 0, len(mapping))
	for key := range mapping {
		keys = append(keys, string(key))
	}
	sort.Strings(keys)
	return keys
}

func buildAdapter(name string, entry adapterEntry, environ func(string) (string, bool)) (base.Adapter, error) {
	kind := entry.Type
	if kind == "" {
		kind = name
	}
	environment, err := resolveEnvironment(entry.Environment, environ)
	if err != nil {
		return nil, fmt.Errorf("serve: adapter %q: %w", name, err)
	}
	switch kind {
	case "memory":
		return base.NewMemory(base.Config{JournalCapacity: entry.JournalCapacity, IDs: entry.ids, Raw: entry.rawMemory}), nil
	case "claude":
		posture, err := claudeToolPosture(name, entry)
		if err != nil {
			return nil, err
		}
		implementation, err := claude.New(claude.Config{
			Executable: entry.Executable, Args: entry.Args, Environment: environment,
			WorkingDirectory: entry.WorkingDirectory, Model: entry.Model, JournalCapacity: entry.JournalCapacity, IDs: entry.ids,
			Tools: posture,
		})
		return implementation, statePostureInConfig(name, wrapBuild(name, err))
	case "codex":
		if entry.Endpoint != "" {
			return nil, fmt.Errorf("serve: adapter %q: a codex \"endpoint\" relays to Codex's shared app-server, which only oxap serves", name)
		}
		implementation, err := appserver.New(appserver.Config{
			Executable: entry.Executable, Args: entry.Args, Environment: environment,
			WorkingDirectory: entry.WorkingDirectory, Model: entry.Model, ApprovalPolicy: entry.ApprovalPolicy,
			Sandbox: entry.Sandbox, JournalCapacity: entry.JournalCapacity, IDs: entry.ids,
		})
		return implementation, wrapBuild(name, err)
	case "acp":
		implementation, err := acp.New(acp.Config{
			Executable: entry.Executable, Args: entry.Args, Environment: environment,
			WorkingDirectory: entry.WorkingDirectory, JournalCapacity: entry.JournalCapacity, IDs: entry.ids,
		})
		return implementation, wrapBuild(name, err)
	case "opencode":
		implementation, err := opencode.New(opencode.Config{
			Endpoint: entry.Endpoint, Agent: entry.Agent, JournalCapacity: entry.JournalCapacity, IDs: entry.ids,
			Username: "opencode", Password: opencodePassword(environment),
		})
		return implementation, wrapBuild(name, err)
	case "pi":
		implementation, err := pi.New(pi.Config{
			Executable: entry.Executable, Args: entry.Args, Environment: environment,
			WorkingDirectory: entry.WorkingDirectory, JournalCapacity: entry.JournalCapacity, IDs: entry.ids,
		})
		return implementation, wrapBuild(name, err)
	case "copilot":
		implementation, err := copilot.New(copilot.Config{
			Executable: entry.Executable, Args: entry.Args, Environment: environment,
			WorkingDirectory: entry.WorkingDirectory, Model: entry.Model, JournalCapacity: entry.JournalCapacity, IDs: entry.ids,
		})
		return implementation, wrapBuild(name, err)
	case "deepseek":
		implementation, err := deepseek.New(deepseek.Config{
			Executable: entry.Executable, Args: entry.Args, Environment: environment,
			WorkingDirectory: entry.WorkingDirectory, Provider: entry.Provider, Model: entry.Model,
			MaxTokens: entry.MaxTokens, JournalCapacity: entry.JournalCapacity, IDs: entry.ids,
		})
		return implementation, wrapBuild(name, err)
	case "hermes":
		implementation, err := hermes.New(hermes.Config{
			Executable: entry.Executable, Args: entry.Args, Environment: environment,
			WorkingDirectory: entry.WorkingDirectory, Model: entry.Model, JournalCapacity: entry.JournalCapacity, IDs: entry.ids,
		})
		return implementation, wrapBuild(name, err)
	default:
		return nil, fmt.Errorf("serve: adapter %q: unknown type %q", name, kind)
	}
}

func claudeToolPosture(name string, entry adapterEntry) (claude.ToolPosture, error) {
	switch {
	case entry.UnrestrictedTools && len(entry.AllowedTools) > 0:
		return claude.ToolPosture{}, fmt.Errorf("serve: adapter %q: set either \"allowed_tools\" or \"unrestricted_tools\", not both", name)
	case entry.UnrestrictedTools:
		return claude.UnrestrictedTools(), nil
	case len(entry.AllowedTools) > 0:
		for _, tool := range entry.AllowedTools {
			if tool == "" {
				return claude.ToolPosture{}, fmt.Errorf("serve: adapter %q: \"allowed_tools\" names an empty tool", name)
			}
		}
		return claude.AllowTools(entry.AllowedTools...), nil
	case entry.AllowedTools != nil:
		return claude.ToolPosture{}, fmt.Errorf("serve: adapter %q: \"allowed_tools\" names no tool; name at least one, or set \"unrestricted_tools\": true to give it the harness default", name)
	}
	return claude.ToolPosture{}, nil
}

func statePostureInConfig(name string, err error) error {
	if !errors.Is(err, claude.ErrToolPostureUnstated) {
		return err
	}
	return fmt.Errorf("serve: adapter %q: state its tool posture: set \"allowed_tools\" to the tools the child may use, or \"unrestricted_tools\": true to give it the harness default", name)
}

func wrapBuild(name string, err error) error {
	if err == nil {
		return nil
	}
	return fmt.Errorf("serve: adapter %q: %w", name, err)
}

func resolveToolSourceEnvironment(entries []string, environ func(string) (string, bool)) ([]string, error) {
	for _, entry := range entries {
		name, _, literal := strings.Cut(entry, "=")
		if literal || name == "" {
			continue
		}
		if _, ok := environ(name); !ok {
			return nil, fmt.Errorf("environment variable %q is not set; export it or write %s=<value>", name, name)
		}
	}
	return resolveEnvironment(entries, environ)
}

func resolveEnvironment(entries []string, environ func(string) (string, bool)) ([]string, error) {
	resolved := make([]string, 0, len(entries))
	for _, entry := range entries {
		name, _, literal := strings.Cut(entry, "=")
		if name == "" {
			return nil, errors.New("environment entry has no variable name")
		}
		if literal {
			resolved = append(resolved, entry)
			continue
		}
		if value, ok := environ(name); ok {
			resolved = append(resolved, name+"="+value)
		}
	}
	return resolved, nil
}

func opencodePassword(environment []string) string {
	found := ""
	for _, name := range []string{"OPENCODE_SERVER_PASSWORD", "OPENCODE_PASSWORD"} {
		for _, entry := range environment {
			if value, ok := strings.CutPrefix(entry, name+"="); ok {
				found = value
			}
		}
	}
	return found
}

type adapterCloser interface {
	Close(context.Context) error
}

func (r *Registry) closeAdapters(ctx context.Context, logger interface{ Printf(string, ...any) }) {
	var all []base.Adapter
	for _, name := range r.Names() {
		all = append(all, r.adapters[name])
	}
	r.placeMu.Lock()
	for _, placed := range r.placed {
		all = append(all, placed)
	}
	r.placeMu.Unlock()
	for _, implementation := range all {
		closer, ok := implementation.(adapterCloser)
		if !ok {
			continue
		}
		if err := closer.Close(ctx); err != nil {
			logger.Printf("serve: close adapter: %v", err)
		}
	}
}
