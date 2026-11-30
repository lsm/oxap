# Decision 0070: One Server with Agent, Provider, and Hub Services

Status: proposed for OXAP 0.2.0
Date: 2026-11-20
Profiles: Agent Control and Model Provider; a separate messaging protocol is proposed
Amends: [the CLI draft](../drafts/cli.md), the [multi-session binding](../drafts/agent-service.md),
the [raw stdio binding](../drafts/endpoint-stdio.md), the CLI form in
[Decision 0027](0027-composed-stdio-profiles.md), the daemon naming and command
in [Decision 0038](0038-one-released-binary-and-a-library-for-every-language.md),
and the compatibility policy in [Decision 0067](0067-the-project-is-named-oxap.md)
for the 0.2 release

## Context

OXAP currently serves Agent Control through a multi-session daemon and a raw
stdio endpoint. Both use the same harness adapter contract. For example, both
construct the same Codex adapter type. The daemon keeps a registry and lets
clients select an adapter at session open. The raw endpoint selects one adapter
at startup. The daemon's old `hub` name now overlaps with a distinct need:
agents and integrations need a common way to exchange messages.

## Decisions

### A configuration file selects the services

`oxap serve --config server.yaml` is the server entry point. `serve` is the
action. A present service section enables that service. An absent section
leaves it disabled. OXAP 0.2 accepts `agent` and `provider` alone or together.
The `hub` section is reserved and rejected until the messaging service ships.
Each service chooses one transport with either `http: <address>` or `stdio: <mode>`.
The file accepts a strict YAML subset and JSON for generated configurations.
The server rejects duplicate or unknown configuration members, an empty
service set, a service without a binding, and conflicting bindings at startup.
Each HTTP listener requires an explicit address. The multi-session Agent
listener keeps its single-user, loopback-only deployment contract.

The top-level service sections contain these members directly; there is no
additional `services`, `binding`, or `transport` object. The normative shape is
[the server schema](../schema/server.schema.json).

| Member | Value and responsibility |
| --- | --- |
| `agent.http` | Multi-session Agent HTTP address |
| `agent.stdio` | `raw` or `multi_session` |
| `agent.adapter` | Registry entry selected at startup; required only for raw stdio |
| `agent.adapters` | Named adapter registry; the built-in type is `oxap` |
| `agent.tool_sources` | Named tool-source registry |
| `agent.provider` | Optional `cohosted` selection, defined below |
| `provider.http` | Provider HTTP address |
| `provider.stdio` | `raw` |

A service declares exactly one of `http` and `stdio`. These are all the allowed
service combinations:

| Agent binding | Provider binding | Result |
| --- | --- | --- |
| Absent | Raw stdio or HTTP | Provider only |
| Raw stdio | Absent, raw stdio, or HTTP | Agent only, or composed services |
| Multi-session stdio | Absent or HTTP | Agent only, or services on separate transports |
| Multi-session stdio | Raw stdio | Rejected: multi-session stdio owns the stream exclusively |
| HTTP | Absent, raw stdio, or HTTP | Agent only, or services on separate or composed transports |

Raw Agent stdio requires `agent.adapter` and a non-empty `agent.adapters`. Two
raw stdio services compose under Decision 0027. Agent HTTP permits a loopback
host and port zero; Provider HTTP requires `127.0.0.1` and a nonzero port.
Two HTTP listeners conflict when their normalized bind addresses and ports are
equal. In particular, `localhost` normalizes to `127.0.0.1`, while `[::1]` is a
distinct bind address and may use the same numeric port. Port zero has no
configured-port conflict. Startup rejects a conflict before opening either
listener or writing state.

| Section | Responsibility | Protocol |
| --- | --- | --- |
| `agent` | Open, resume, and drive sessions through configured adapters | Agent Control |
| `provider` | Describe models and serve inference | Model Provider |
| `hub` | Register agent instances and route messages and events | Agent messaging, to be specified |

### Agent Control owns both agent bindings

`agent.adapters` is the registry for the Agent service. It can include OXAP's
own loop and adapters for external harnesses such as Codex and Claude Code.
The [multi-session binding](../drafts/agent-service.md) uses that registry to resolve the
adapter selected at session open. The [raw stdio binding](../drafts/endpoint-stdio.md)
takes an adapter name from its binding configuration and carries raw Agent
Control envelopes. Both resolve adapters from `agent.adapters`. A raw binding
that names a missing adapter fails at startup. The binding determines when the
adapter is selected and how requests are framed.

Selecting raw stdio in both `agent` and `provider` composes the two profiles
on the process's single stdin and stdout. A single raw stdio selection serves
only its profile. The multi-session stdio wrapper requires exclusive use of
the stream. [Decision 0027](0027-composed-stdio-profiles.md) governs the
composition, including routing by profile regardless of configuration order.
Using the co-hosted Provider requires explicit selection. Provider credentials
remain scoped to the connection and profile that received the grant.

`agent.provider: cohosted` is that explicit selection. It requires
`provider.http`; merely enabling a Provider, including one on raw stdio, never
selects it for an Agent. The setting opts every built-in `oxap` adapter in the
Agent registry into a Model Provider client for that configured loopback
listener. External harness adapters retain their own configured model routes.
There is no request-level selector, implicit fallback, or special model id for
the co-hosted Provider.

### Hub owns messaging

An agent connects to the Hub and registers a routable instance identity. Agent
kind, such as Codex or Claude Code, describes the instance. Direct messages
address a specific instance. Publications address topics, and the Hub delivers
them to matching subscribers. An integration can publish a PR comment event
through the same topic mechanism. Hub runs independently or beside the other
services. An agent or integration registers through the Hub protocol.
Co-hosting creates no registration or binding between an Agent session and a
Hub instance.

The first deployment target is local and self-hosted. The recipient decides
whether a delivery is a notification or should schedule work. Agent Control
continues to govern the lifecycle of any run. The Hub protocol draft must
define the wire, authorization, delivery guarantees, and reconnect behavior
before Hub ships. The Agent and Provider cutover can ship independently in
0.2. Internet hosting is a later deployment target.

### The 0.2 cutover uses one set of names

- Replace the old `hub` command and positional `serve` forms with the
  configuration-driven `serve` entry point. The 0.2 cutover ends the `oapx`
  binary alias window from Decision 0067. SDK launchers use `oxap` and give
  the spawned server a config file, leaving stdin available for the protocol.
- Use Agent Service in product documentation for the existing multi-session
  daemon and rename its draft to `drafts/agent-service.md`. Update the affected
  public SDK types, examples, and test harnesses together. Keep the published
  OXAP package names.
- Use `OXAP_*` for public environment settings, including `OXAP_SDK_BINARY_*`,
  and `oxap` for the built-in adapter name. Remove the old spellings and
  data-directory fallbacks. When only legacy state exists, startup reports
  that it needs migration before creating new state. Keep the existing OS
  credential-store identifier and leave stored credentials in place.
- Set the protocol identity to `oxap` and the wire version to `0.2`. Replace
  the `open-agent-protocol.` prefix of each profile with `oxap.`, giving
  `oxap.agent-control-core` and `oxap.model-provider-core`. For Agent Service
  transport events, replace the `oap-` prefix with `oxap-` and retain each
  event's suffix. Validate the protocol and version before profile routing.
  A recoverable request on the retired wire receives a correlated
  `unsupported_version` error. Agent Control gains this error code in 0.2.
  The 0.2 binding specs define the error's form and framing for raw stdio,
  multi-session stdio, and HTTP. Existing framing error rules apply when a
  request cannot be correlated. Preserve capability revision pins, native
  harness identifiers, and release artifacts.

The built-in adapter rename also changes its registry type and default adapter
name to `oxap` and its endpoint id from `oapx.agent` to `oxap.agent`. Its session-open
settings use only `metadata.oxap`, and its settings updates and run-event
extensions use only `extensions.oxap`. The 0.2 readers and writers do not retain
`metadata.oapx` or `extensions.oapx` aliases. Other adapters keep their declared
endpoint ids, and native harness identifiers stay unchanged.

Legacy-state detection covers exactly two directories: `~/.oapx` when `~/.oxap`
is absent, and the current workspace's `.oapx/` when its `.oxap/` is absent. It
does not search parent directories or any older directory name. When only the
legacy directory exists, a command that initializes runtime state exits nonzero,
names the legacy and expected new paths, and asks for manual migration before
creating or writing state. It neither reads the old files nor creates the new
directory. When both directories exist, only the new one is used and the old one
is left untouched. Nothing moves or deletes either directory automatically. The
OS credential-store identifier `ai.hyperneo.oap` and its stored credentials stay
unchanged and are not legacy-state detection inputs.

Only the multi-session client type changes its public SDK name:

| Surface | 0.2 name | Retired 0.1 name |
| --- | --- | --- |
| Go `go/client` | `AgentServiceClient` | `Client` |
| TypeScript `@oxap/client` | `AgentServiceClient` | `OapClient` |
| Rust `oxap-client` | `AgentServiceClient` | None; this is its initial public name |

Go's `New` and TypeScript's `dial` keep their names and return
`AgentServiceClient`. No other public SDK type names change: in particular,
`Session`, `OapSession`, `OapError`, and the four SDKs' Agent and Provider APIs
keep their existing names. Published package names also stay unchanged.

The Go and Rust repository server tools accept the same JSON or strict YAML
file, validated by the same server schema and combination rules. Accepting the
file does not claim an unimplemented service or adapter: the tool reports
`unavailable` before listening rather than substituting another runtime. These
remain repository tools, not additional released binaries. Rust's native SDK
backends keep the existing SDK API and do not introduce a second configuration
format.

### Retired-wire errors use the current envelope

The retired wire is the pair `protocol: "open-agent-protocol"` and
`version: "0.1"`. A 0.2 server checks that pair before profile routing or
profile-specific payload decoding. Its refusal is a 0.2 message: wherever the
binding returns an envelope, that envelope carries `protocol: "oxap"`,
`version: "0.2"`, and a fresh response id. It does not echo the retired
protocol identity or version.

| Binding | Correlation supplied by | Refusal shape and status |
| --- | --- | --- |
| Raw stdio | Non-empty string envelope `id` | The served current profile's ordinary error envelope; composed routing follows the rules below |
| Agent Service stdio | Valid outer numeric transport `id` | The outer transport error with `code: "unsupported_version"`, `ok: false`, and `result: null`; no nested envelope |
| Agent Service HTTP | Non-empty string nested envelope `id` | `400 Bad Request` carrying one Agent Control `error.response` envelope, never SSE |
| Provider HTTP | Non-empty string envelope `id` | `200 OK` carrying one Model Provider `error` envelope with `protocol_versions: ["0.2"]`, never SSE |

Profile validity does not decide whether a retired request is correlatable. On
raw stdio and HTTP, a non-empty string request `id` is sufficient even when the
`profile` is absent, unknown, or wrong; the response's `in_reply_to` repeats
that id exactly. A request without such an id follows the binding's existing
framing or decode-error rules. Multi-session stdio instead correlates on its
valid outer transport id, so the nested envelope does not need an id. The
response profile and exact wire shape are defined by the [raw stdio binding](../drafts/endpoint-stdio.md#retired-01-requests-in-oxap-02),
the [Agent Service binding](../drafts/agent-service.md#retired-01-requests-in-oxap-02),
and the [provider HTTP binding](../drafts/provider-http.md#retired-01-requests-in-oxap-02).

## Consequences

- Decision 0038's multi-session daemon becomes the Agent Service, reachable
  through the `agent` section under `oxap serve --config`. The single released
  binary continues to carry Agent and Provider as separate protocols.
- Update the CLI draft, bindings, SDK launchers, and migration guide in the
  implementation PRs. This decision records the target architecture and
  supersedes the older naming policy when the 0.2 cutover ships.
- Update the shared conformance suites and their Zig, Go, and Rust runners.
  Verify that the packaged build serves a multi-adapter Agent service and
  composes raw Agent and Provider on stdio. Publish the 0.2.0 release after
  those paths work. Hub has its own release gate, based on its protocol draft.
