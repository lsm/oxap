# OXAP Command Line: One Verb Set

Status: proposed design
Governs: the `oxap` command line
Follows: [Decision 0032](../decisions/0032-go-and-zig-are-peers.md)
Amended by: [Decision 0038](../decisions/0038-one-released-binary-and-a-library-for-every-language.md),
which is folded in here: **one released binary, and a library for every
language.** `oxap` is the released Zig binary. The Go tree carries the same
verb set — as `goxap`, matching `oxap` — and is run from the repository with
`go run ./go/cmd/goxap`; it is not installed, and nothing a user reads should
suggest installing it. So a rule below binds `oxap`, and where the Go tree
carries the verb it means the same thing there.

The two trees once grew different verbs, and the same word meant different
things: `goxap serve` started a multi-session daemon, while `oxap serve agent`
served one agent loop. This draft fixes one verb set. The `goxap` column records
what the repository's Go tool carries, so the two trees can be compared; it is
not a second product.

## Verbs

| verb | meaning | `oxap` (released) | `goxap` (repository tool) |
|---|---|---|---|
| `tui [--context-window N]` | the terminal UI as an `agent-control-core` client: its runs go as envelopes through the in-process endpoint to the `oxap` backend; bare `oxap` starts it | yes | — |
| `tui --attach URL [--adapter NAME]` | the same client over a running `oxap serve --config` Agent HTTP listener: it opens a session on the named adapter (`oxap` by default), follows each run's SSE stream from its first event, and closes the session on exit. The model is chosen at open through `metadata.oxap.model`, since the hub has no switch route | experimental | — |
| `oxap serve --config F` | start the Agent and/or Provider selected by a JSON or strict YAML service document | yes | — |
| `serve agent --backend B` | one Agent endpoint over raw stdio per [endpoint-stdio](endpoint-stdio.md) | use `serve --config F` with a raw Agent | yes |
| `serve provider` | Provider role | use `serve --config F` with a Provider binding | answers `unavailable` |
| `serve agent,provider` or `serve provider,agent` | both profiles on one pipe (Decision 0027) | use `serve --config F` with two raw stdio bindings | answers `unavailable` |
| `hub [--config F] [--addr ADDR \| --stdio]` | the multi-session daemon: an adapter registry, fan-out, cursor replay, HTTP+SSE or the stdio transport-object wire, per [Agent Service](agent-service.md) | removed in 0.2: `serve --config F` with a multi-session Agent binding | yes |
| `validate [--format human\|json] [--mode strict\|tolerant] [--pack DIR]... [--provider] TRACE...` | judge traces: decode, schema, semantic | yes (packs, modes and some semantic rules still porting) | yes |
| `conformance [--command CMD] [--format text\|json]` | drive an endpoint and judge what crossed the pipe | yes, first slice: the handshake and one submitted run; the interaction, tool, queue, model and auth groups are still to come | yes |
| `check` | the repository's own schemas, fixtures and reference path | not yet | yes |
| `run`, `auth`, the TUI (bare invocation) | the product's own loop and credentials | yes | — |

For `oxap serve --config F`, the [service config schema](../schema/server.schema.json)
defines the Agent and Provider bindings. See the
[server migration guide](../docs/server-config-migration.md) for the command mappings. Two `stdio: raw` sections share
one pipe under [Decision 0027](../decisions/0027-composed-stdio-profiles.md).
An Agent `stdio: multi_session` uses the pipe exclusively. The Agent HTTP
listener writes its address to stderr when the Provider owns stdio.

`oxap run` reaches its endpoint through `serve --config`. With
`--backend X --config F`, it copies registry `F`'s entry `X` and its
`tool_sources` into a generated service document. That entry is checked as a
service-config entry: a field the entry's type does not take, such as
`unrestricted_tools` on `codex`, and a tool-source `auth` other than
`{env: NAME}` are refused. `oxap tui` still reads the registry leniently.

In 0.2, `oxap hub` and old `oxap serve` forms, including positional Agent and
Provider roles, exit 2 and point to `oxap serve --config F`. Move the registry
under `agent`, choose a binding, and convert hub flags to the session settings
below.

Set `agent.provider: cohosted` explicitly to select the configured
`provider.http` for built-in `oxap` Agent adapters. The Agent uses the
existing Model Provider client over that loopback listener, which resolves
credentials on the Provider side. External adapters retain their configured
model routes. Co-hosting raw stdio profiles leaves their credentials and
model selection independent.

Native model clients and TLS remote-provider clients honor the standard HTTP,
HTTPS and fallback proxy environment variables. `OXAP_ATTEMPT_AUDIT_ID` enables OpenAI/Codex Responses
model-attempt JSONL on stderr with a bounded non-secret correlation label.
Each record has only the label, a process-wide attempt number and a fixed
outcome. See
[HTTP transport and audit](../docs/http-connect.md).

For a service document whose only service is a raw-stdio `agent` naming a
type `oxap` entry, `OXAP_PROVIDER_SERVICE_URL` selects a
remote provider service and `OXAP_PROVIDER_SERVICE_SECURITY` selects `loopback`,
`tls` or `mesh_proxy`. Optional `OXAP_PROVIDER_SERVICE_TOKEN` supplies its bearer
header on every service request. A token requires a URL and an RFC 6750
b64token value consisting of ASCII letters, digits and `-._~+/`, followed by
optional trailing `=` padding. Inherited child environments omit this variable.
Invalid token configuration produces a typed startup refusal. The token stays outside OXAP data and diagnostic output,
and authenticated requests refuse redirects. A raw built-in Agent launch
with both remote-provider settings and a Provider binding exits 1 before
serving. To use the Provider HTTP binding in the same document, set
`agent.provider: cohosted` and clear the remote-provider settings.

In `goxap`, `--timeout` gives one answer wait one budget for the whole wait, not one
per line: a response, event or control answer is judged on the deadline from the
moment the runner starts looking, a frame it did not ask for spends that budget
rather than renewing it, a match already buffered is still returned, and a control
frame the endpoint does not implement still skips. Two things are outside that rule,
and neither is claimed fixed: the end-of-stream drain renews per line on purpose,
because it waits for the endpoint to stop talking rather than for an answer; and
`oxap` still renews per line in its runner, so `oxap conformance --timeout-ms` waits
on a chatty endpoint indefinitely until Zig carries the same absolute budget.

The multi-session daemon is `oxap serve --config F` with a multi-session Agent
binding, and `goxap serve` with no role in the Go tool. `goxap serve agent`
selects a one-session endpoint.

Both binaries carry the registry, the stdio transport-object wire and HTTP and
SSE: `oxap` through the service document, `goxap` through `--config` and
`--addr`. A build that lacks one answers `unavailable`, naming
it, rather than silently falling back — a host that asked for a transport this
build does not serve is told so rather than handed a pipe, because a pipe answers
the requests that fit it and is silent about the rest.

## Rules the verb set follows

- **A backend or verb an implementation does not carry answers `unavailable`**,
  naming it, and exits non-zero. It never falls back to something else
  silently.
- **`oxap serve --config` takes a service document.** `goxap` and `oxap run`
  take adapter registries where documented. The `environment` list is an
  allowlist, and an optional harness `version` resolves against the harness
  catalog (Decision 0033).
- **Exit codes:** 0 when the verb succeeded and everything judged passed; 1 when
  something judged failed; 2 for a usage error; 3 when the binary could not
  judge (an unreadable input, a rule it has not ported that the input needs).
- **`--format json` output is shared.** `validate` prints an array of
  `{file, valid, diagnostics}`, each diagnostic carrying at least `phase`,
  `code` and `index`, and `line` when the input had lines. `oxap` adds
  `"complete": false` while its semantic port is partial, and drops it once it
  is not. A differential job compares the two outputs field by field.

## Service configuration for 0.2

[Decision 0070](../decisions/0070-one-server-with-agent-provider-and-hub-services.md)
defines a service document. Declare exactly one transport per enabled service:

| Service | Transport | Required settings |
|---|---|---|
| Agent | `stdio: multi_session` | None |
| Agent | `stdio: raw` | `adapter` names an entry in `agent.adapters` |
| Agent | `http: <address>` | A loopback host and port |
| Provider | `stdio: raw` | None |
| Provider | `http: <address>` | `127.0.0.1` and a nonzero port |

```yaml
agent:
  http: "127.0.0.1:6270"
  adapters:
    demo:
      type: memory
provider:
  stdio: raw
```

Agent HTTP accepts `127.0.0.1`, `localhost` (bound as `127.0.0.1`), and
`[::1]`. Quote IPv6 addresses. Ports contain one to five ASCII digits and
range from 0 to 65535. Port zero lets the OS choose an Agent HTTP port.
Two HTTP bindings cannot claim the same IPv4 loopback port. Multi-session
stdio takes the stream exclusively. Agent and Provider may both declare raw
stdio.

Use [the server schema](../schema/server.schema.json) to validate a decoded
document. Agent adapters and tool sources use named mappings. The
multi-session binding resolves an adapter on session open. Raw Agent stdio
selects one at startup. The loader rejects duplicate and unknown members,
an empty service set, and any `hub` section. A remote tool source's
`auth` takes an environment reference such as `{env: TOOL_TOKEN}`.

A multi-session Agent binding, `http` or `stdio: multi_session`, takes four
optional session settings. Raw Agent stdio refuses them.

| Member | Meaning |
| --- | --- |
| `session_history` | Path of the session history; `""` keeps none. Absent means `~/.oxap/sessions.jsonl`. |
| `park_after` | Whole seconds a session may idle before its harness stops; `0` never parks. Absent means 5. |
| `save_sessions` | Whether built-in loop sessions are saved. Absent saves them when `HOME` is set. |
| `session_tool_sources` | Directory of one-time tool-source grants. Only `stdio: multi_session` accepts it. |

A type `oxap` adapter entry takes an optional `model`, a model ref
`provider/api@model` its catalog lists, as the session's starting model; a
session may still choose another at open. When the entry is the raw-stdio
`agent` and names no `model`, `OXAP_MODEL` supplies it. Raw Provider stdio takes an optional
`specimens: true`, which answers specimen requests per
[provider-stdio](provider-stdio.md); Provider HTTP refuses it.

The configuration accepts JSON and a YAML subset: one document with string
keys, indented block or flow collections, comments, plain scalars, single
quotes with doubled apostrophes, and double quotes with JSON escapes. Plain
booleans, nulls and decimal integers use YAML 1.2 Core spellings. Other
plain scalars such as `yes` or `off` are strings. Quote strings that look
like the supported typed scalars. Anchors, aliases, tags, merge keys,
complex keys, block strings and additional documents are refused. YAML
syntax errors include a line and column.

The repository's Rust server, `oxap-rust-hub serve --config F`, reads the same
document in JSON or, for a `.yaml` or `.yml` file, the same strict YAML subset,
with the same refusals at the same line and column, and serves its Agent section on any of the three Agent
bindings. A file without a service section is still read as an adapter
registry; a YAML file is always a service document. It never parks a session and saves no built-in loop sessions. It
answers `unavailable` and exits 1 before listening or writing state for a
Provider section, a nonzero `park_after`, `save_sessions: true`,
`session_tool_sources`, an entry's `model_provider` or `model_endpoint`, and a
tool source's `auth` or `headers`. Like the other two trees, it locks the
session history and refuses one another hub holds.

Its type `oxap` entry serves the native Rust agent loop, on Unix only, and only
from a service document. An entry's `model` must name a model its provider
catalog lists; the catalog comes from the environment and the credential store, as for
Rust Provider stdio, plus the custom providers `~/.oxap/providers.json`
declares. That file is read on the Zig runtime's rules, and one it refuses adds
no provider; a `base_url` carrying a user, password, query or fragment is
refused too, so no credential reaches a published endpoint. A custom provider
lists what its `/v1/models` answers, with its declared key and headers, narrowed
to the models it declares when it declares any; when the listing fails or is
empty it lists the declared models. An `overrides` row moves a catalogued row
the catalog loader serves, or `anthropic` or `openai-codex`, to its `base_url`
on the row's first implemented wire, or `deepseek`'s completions wire, adds its
headers over the catalogued ones,
and narrows the row's listing to the `models` it names, listing them as named
when the row's listing returns nothing, as Zig does; an address
set by `OXAP_BASE_URL` or the row's variable wins, and the row then keeps its
catalogued headers and models. A moved row lists through its catalogued models
path, with the `/v1` the catalogued address carried. A row moved to an origin
none of its catalogued addresses has gets the key its variable holds and never
the stored one, unless the row says
`forwards_credential: true`, which also lets a stored `anthropic` or
`openai-codex` login reach the new address; with no key it is still listed,
through a request carrying none. An `openai-codex` override lists the models it
names. An
entry naming no `model` opens on the default `oxap tui` saves in
`~/.oxap/config.json`, as Zig does: the listed model with that `model` id,
`provider` and `api`, then the same id and provider on any API, and otherwise
the first model listed. An open may name
another listed model; a run cannot. An open sets the session's reasoning level
from its `reasoning_level` or its `metadata.oxap` `thinking_level`, and its
context window and output limit from that metadata's `context_window` and
`output`; a settings update changes the reasoning level, but not, as Zig does,
the window or the output limit. An open's `compaction_policy` and a settings
update set when the loop compacts between turns, from the next run, and the run
reports each compaction as `run.compaction.started` and `run.compaction.ended`. A
`session.compact` request runs a compaction as a run of its own that settles
`compacted` with the summary. The loop works in the
server's working directory, runs every call without asking, and may attach the
document's `tool_sources`, a process inheriting only the variables its entry
lists. An open may provide tools the opening participant executes; each call to
one waits for that participant's `action.call.resolve`, as in Zig, though Zig
also discloses and enforces limits on how many there are, their names and
their schema dialect, and this server does not yet.

## Migration

- Convert old `oxap` launch commands using the [server migration guide](../docs/server-config-migration.md)
  (Decision 0070). `goxap` keeps `hub` and a role-less `serve` for repository tests.
- `goxap endpoint --adapter A` becomes `goxap serve agent --backend A`. `endpoint`
  stays as an alias until the conformance runner and its callers move.
- `oxap`'s superseded flags are gone and exit 2: `--oap` and `--oap-provider`
  name `oxap serve --config`, whose raw stdio entries serve one profile, and
  `-p` names `oxap run`. `--tui` was removed: it now says to run `oxap`.
