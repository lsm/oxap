# Design: list and choose a session's tools and skills

Status: design, not implemented. Written 2026-12-02 and revised the same day
after review, last to make it one protocol for every supported harness.
Revised 2026-12-04: Codex run selection reattaches through an unload, after
the PR 5 probe showed a loaded thread ignores a new `config`.

## Problem

A control layer cannot configure an oxap session's tools and skills: it can
list tools on two adapters, choose them on one, and do neither for skills on
any. Users of most harnesses therefore cannot use oxap for something every
harness does. This design gives the protocol one general way to list and
choose tools and skills. Each harness declares which parts it supports, and
clients degrade predictably where a part is missing.

[Decision 0003](../../decisions/0003-staged-unit-graduation.md) kept skills
off the wire "until two or more independent implementations need one". Codex
(`skills/list`, probed at its pin) and OpenCode (`skill.list`, in its pinned
source) each list skills natively, so that bar is met.

## The protocol model

### What is listed

- **Tools**: `action.tools.list.request` / `.response`, which exists. A
  response lists the session's tools, each with `name`, `description`,
  `input_schema` and a `source` the same response declares
  ([Decision 0008](../../decisions/0008-tool-sources.md),
  [Decision 0048](../../decisions/0048-a-provided-tool-names-a-source-when-tools-are-listed.md)).
  It includes every source the open attached, described exactly as the open
  published it.
- **Skills**: `skills.list.request` / `.response`, new, shaped like the tool
  listing. The request carries `session_id` and `allow_degraded_features`.
  The response envelope requires `capability_revision`, like
  `models.response` and `action.tools.list.response`, so a client can pair the
  listing with a descriptor. The payload is `skills: [{ name, description,
  enabled }]`, with `name` unique in the session. `enabled` is the harness's
  own value when no run is started, and that value with the started run's
  `skill_choice` applied while one is. No path, scope or file content goes on
  the wire.

A listing that cannot show everything the session can call is advertised
`degraded`, with a reason saying what is missing.

An MCP `action.call.*` payload carries `source` exactly when the catalog in
force attributes the tool, as Decision 0008 says: after the session has
served a listing, the listing's attribution; before that, only a source the
open attached; otherwise none.

The native Rust run applies the permission gate before dispatching an attached
MCP tool. Discovery classifies a tool with a server-declared
`destructiveHint: true` as destructive and other MCP tools as external. The
standard permission engine refuses destructive calls and prompts for external
calls under its default policy. A session without a gate that handles these
classifications refuses MCP calls.

### What is chosen

- **Tools**: `tool_choice`, which exists, on `session.message.submit.request`
  and on the open message, as `{allowed}` or `{disallowed}`
  ([Decision 0022](../../decisions/0022-tool-choice-is-a-filter-here-and-a-mode-there.md)).
  An `allowed` name the catalog does not list is `unsatisfiable`. A
  `disallowed` name that matches nothing is accepted
  ([Decision 0023](../../decisions/0023-a-denylist-does-not-assert-the-catalog.md)).
- **Skills**: `skill_choice`, new, in the same two places, as `{disallowed}`
  only. Turning skills off is all the harnesses below can do, so nothing
  more is offered.

Both are run-scoped: a choice applies to the run its submission starts or
queues, nothing is retained, and session state gains no field.
[Decision 0021](../../decisions/0021-a-tool-policy-says-whether-it-outlives-its-run.md)
already defines this as the behaviour of a policy with no retained state.
Session scope stays deferred, as Decisions 0021 and 0022 left it. The timing rules:

- A queued run gets its policy when it is dequeued.
- A submission with no choice runs with nothing excluded.
- An adapter applies a changed policy before the run's first turn. If it
  cannot, the run fails then, so no run executes under a weaker policy than
  it was admitted with.
- A steer carries no run controls (Decision 0013): one carrying either
  choice is refused before admission, and the running run keeps its policy.

### How a harness declares what it supports

Four capability keys, each with the usual `level`. `level: "unavailable"`, or
an absent key, means the part is not offered:

| Key | Gates | Exists? |
| --- | --- | --- |
| `action.tools.list` | the tool listing | yes |
| `skills.list` | the skill listing | new |
| `run.tool_selection` | `tool_choice` | yes |
| `run.skill_selection` | `skill_choice` | new |

The two selection keys disclose `scope: "run"`. They can also carry
`constraints.unexcludable`, which is new: the names of tools, or skills, the
session can call but the harness cannot turn off. Decision 0005 requires a
harness's limits to be machine-readable, as `fixed_result` already is, so
that a refusal is checkable in both directions. The rule, in a decision
amending Decisions 0005, 0022 and 0023:

- An `allowed` list that omits an `unexcludable` name is unsatisfiable,
  because that name would stay callable whatever the list says. Naming
  every `unexcludable` name satisfies this constraint; the catalog check
  still applies to the list's other names, so an unknown name is still
  refused when the catalog is known. On Codex, the twelve built-ins alone
  are a valid list, meaning "no MCP tools this run".
- Names in `unexcludable` count as listed for the catalog check of
  Decisions 0022 and 0023, because the endpoint advertises them.
- A `disallowed` name that is in `unexcludable` is unsatisfiable.
- A `disallowed` name that matches nothing is still accepted.
- The Go, Rust and Zig validators read the member and extend their
  satisfiability check with it, so they accept the refusal it predicts.
  Without that, their `unsatisfiable_control` diagnostic would flag a
  correct refusal. A refusal of a policy that violates no constraint is
  still that diagnostic.

This does not contradict Decision 0023. Its catalog check applies to names a
client writes, judged against the tools the endpoint lists, and every
`unexcludable` name is one the endpoint itself advertises. A client that
writes no `allowed` list and no unexcludable name is never refused.

Nor does it bring back the failure an earlier draft had. That rule let an
`allowed` list stand only if it named every built-in, while the listing
shows MCP tools only, so a client had to name tools the endpoint never
listed, and Decision 0022 refused exactly those names. Counting
`unexcludable` names as listed removes that conflict: the client copies
names the endpoint advertised.

When a harness gains a new way to list or turn something off, its adapter
raises the key's level, shrinks `unexcludable`, or drops `degraded`. Nothing
else in the protocol changes, and the descriptor's capability revision moves.

### How clients degrade

- A key that is absent or `unavailable`: show nothing for that part.
- A key at `degraded`: name it in `allow_degraded_features` to use it, and
  show the listing as partial, using the key's `reason`.
- Names in `unexcludable`: show them without an off-switch.
- A refusal: `unsupported_feature` for an unadvertised key,
  `capability_degraded` when the opt-in is missing, and `unsatisfiable` with
  the offending entry otherwise.

Every hub surface that carries `tools` also carries `skills`, since Decision
0003 does not count a unit finished while a surface cannot express it: a
stdio op `skills`, an HTTP route `GET /sessions/{id}/skills` in each hub
tree, `Session.Skills` in `go/client`, `skills()` in `clients/ts`, and rows in
`drafts/agent-service.md` naming the pinning tests.

The memory reference adapter executes all of it, as Decision 0003 requires
first: it lists a fixed set of scripted tools and skills, declares one
scripted `unexcludable` tool, and applies both choices deterministically,
with every refusal above.

Not included: skill allowlists, installing or editing skills, and invoking
a skill. Choosing at session start is a separate later unit (see "Later
unit: session-scoped choice").

## How each harness maps onto the protocol

Native means the harness does it. Emulated means the adapter does it on the
harness's behalf. "Not recorded" means neither the harness's `research/`
ledgers nor the checks below show it, not that the harness lacks it. The
Claude, Copilot and Pi rows also use each CLI's `--help`, run locally:
Copilot 1.0.114 (its pin), Claude Code 2.1.332 (pin 2.1.330) and Pi 1.0.4
(pin 1.6.0). The OpenCode row reads its pinned source (v2.3.2).

| Harness | List tools | List skills | Turn a tool off per run | Turn a skill off per run |
| --- | --- | --- | --- | --- |
| Codex app-server | native for MCP tools (`mcpServerStatus/list`); built-ins not listable, so `degraded` | native (`skills/list`) | emulated for MCP tools (per-thread `config`, reattached before the run); built-ins `unexcludable`, so `degraded` | emulated, `degraded`: per-thread `skills.config`, reattached before the run; earlier skill instructions stay in history |
| Claude Code | native, `degraded` (`system/init`, none before the first turn); already advertised | not recorded: the pinned corpus's `system/init` carries `slash_commands`, no `skills` | emulated for any tool (`PreToolUse` hook); already advertised | not possible per run: `--disable-slash-commands` turns all off at start |
| oxap's own loop | native; already advertised | n/a: the loop has no skills | native once built: the loop owns its tool registry | n/a |
| OpenCode | not recorded (`mcp.list` lists MCP servers) | native (`skill.list`) | not recorded (agents carry `allow`/`deny`/`ask` permission rules) | not recorded |
| Pi | not recorded | not recorded | not possible per run: `--tools` / `--exclude-tools` at start | not possible per run: `--no-skills` turns all off at start |
| Copilot CLI | not recorded | not recorded (`copilot skill` manages them) | not possible per run: `--available-tools` / `--excluded-tools` / `--disable-mcp-server` at start | not recorded |
| DeepSeek harness | not recorded | not recorded | not recorded (profile `--patch` overlays apply at start) | not recorded |
| ACP | not possible: ACP proves no tool catalog (ledger) | not recorded | not recorded | not recorded |
| Hermes | native, recorded only at an older pin (session info lists `tools`) | same (`skills`) | not recorded | not recorded |

Each adapter advertises a key only after a ledger probe on its pinned binary
proves the mechanism its row names. A "not recorded" cell starts with that
probe. A harness that can turn things off only at start (Pi, Copilot CLI,
Claude's skills) cannot honour a run-scoped choice. It leaves the `run.*`
selection keys unadvertised and uses the session-scoped unit below.

## Codex: the reference implementation

Codex goes first because its row is complete. Checked against the pinned
0.171.0 binary's generated schema, its source at the release tag, and by
driving it with a throwaway `CODEX_HOME`:

- `mcpServerStatus/list {threadId}` returns each MCP server of a thread with
  its tools (`name`, `description`, `inputSchema`). No method lists Codex's
  built-in tools: the only client request naming a tool is
  `mcpServer/tool/call`.
- `thread/start` and `thread/resume` take a free `config` override, which is
  parsed strictly: `skills.config: [{name, enabled: false}]` and
  `mcp_servers.<name>.enabled_tools` were accepted, and
  `skills.config: "nope"` was refused. Per server, `enabled_tools` and
  `disabled_tools` filter that server's MCP tools. No switch turns off file
  edits (`apply_patch`). A few built-ins have one (`features.shell_tool`,
  `tools.web_search`), but none is proven to remove a tool the adapter
  reports, so none is used.
- `skills/list {cwds}` returns `name`, `description`, `enabled`, `scope` and
  `path`. `skills/config/write` writes the user's global config and is not
  used.

The adapter names every call it reports: an MCP call is
`mcp.<server>.<tool>`, and the built-ins are `codex.command`,
`codex.file_change`, `codex.subagent.activity`, and `codex.collab.<tool>` for
each of the nine values of Codex's `CollabAgentTool` enum (`spawnAgent`,
`sendInput`, `resumeAgent`, `wait`, `closeAgent`, `sendMessage`,
`followupTask`, `interruptAgent`, `listAgents`).

The Codex adapter:

1. Advertises `action.tools.list` at `degraded` ("MCP tools only"),
   answering from `mcpServerStatus/list`, with each server as a source.
2. Advertises `run.tool_selection` at `degraded`, `scope: "run"`, with all
   twelve built-ins in `unexcludable`. An excluded MCP tool goes into its
   server's `disabled_tools` under its raw MCP name, looked up from its
   listing entry, not as `mcp.<server>.<tool>`. Codex matches that list
   against the raw name (`ToolFilter::allows` in `codex-rs/codex-mcp`), so
   the prefixed name would match nothing.
3. Advertises `skills.list` at `native`, from `skills/list {cwds: [session
   directory]}`.
4. Advertises `run.skill_selection` at `degraded`, `scope: "run"`, applied as
   `skills.config` entries with `enabled: false`. It is `degraded` because
   an exclusion removes a skill only from the latest skill instructions: the
   thread's history keeps the instructions of earlier turns, so a skill
   enabled in an earlier run is still described there. The key's `reason`
   says that and names the mechanism, reattaching the thread with new
   `config`, as Decision 0003 requires to be disclosed.
   `skills/list` takes no thread and does not reflect a thread's
   `skills.config`, so the adapter computes `enabled` itself: the
   `skills/list` value with the started run's `skill_choice` applied.
   Between runs that is the harness's own value even though the thread
   still carries the last run's filter; no turn runs until the next run's
   resume replaces it. `run.tool_selection` uses the same mechanism and
   says so in its `reason`; it stays `degraded`, the lower level, because of its
   `unexcludable` built-ins.

Both filters ride the `config` the adapter sends, and Codex reads it only
when it loads a thread: `thread/resume` on a loaded thread succeeds and
keeps the old configuration. So the adapter launches `app-server` with
`-c thread_unload_delay_secs=0` and keeps one fact, the `config` of the
thread's current load. It sets that fact only when a `thread/start` or
`thread/resume` succeeds and clears it when a reattach starts. When a run starts with a policy that
differs from that fact, or with no fact, the adapter reattaches before
`turn/start`:

1. `thread/unsubscribe`, accepting any status. The adapter watches for
   that thread's `thread/closed` from before it sends this request, so a
   close that arrives ahead of the reply counts for step 2.
2. Only if the status was `unsubscribed`, wait up to the adapter's request
   timeout for `thread/closed` for that thread. A timeout goes on to step 3.
   `notSubscribed` and `notLoaded` go straight to step 3.
3. `thread/loaded/list`. If it still lists the thread, the run fails.
4. `thread/resume` with the new `config`. If it fails, the run fails.

A failed run fails before `turn/start`, and the next run reattaches from
step 1 again. No step depends on what an earlier attempt saw, so a timed-out
close, a late `thread/closed` (which the adapter ignores outside a reattach), or
a failed resume needs no second notification: step 1 reports `notLoaded` or
`notSubscribed`, nothing waits, and step 3 decides. Step 3 confirms only the unload. That a
resume of an unloaded thread applies the new `config` is the PR 5 probe's
evidence. Queued runs may wait (Decision 0007), but at most one run is
started, so no turn is in flight.

A thread with no completed turn has no rollout, so after an unload
`thread/resume` refuses it (`no rollout found`). So the adapter puts the
open message's choices, when it carries any, into the `thread/start`
`config`, and a first run whose policy still differs from that fact fails
before `turn/start`, under the timing rule above, without unloading. The
key's `reason` says that a first run's choice must ride the open message.
The adapter never replaces the thread: its id, which the hub records at
open and a reopen resumes (Decision 0040), stays the session's native id.

An entry that relays to a running app-server through an `endpoint` (Zig's
`codex-bridge`) cannot pass `-c` and runs whatever version that server is,
so it advertises neither `run.tool_selection` nor `run.skill_selection`.

The Zig adapter
already sends `mcp_servers` in `config`. The Go adapter sends only reasoning
and compaction settings, and the Rust adapter sends no `mcp_servers`.

## Later unit: session-scoped choice

This unit covers choices at session open for Pi, Copilot CLI and Claude's
skills, after the run-scoped units have landed. It amends Decision 0021,
which deferred session-scoped tool policy
and a restriction at open until a retained policy and a state field to
report it existed, and Decision 0022, which kept that deferral; this unit
supplies both. It reuses the same filters and the same `unexcludable` rule,
and adds nothing else:

- **Where**: `tool_choice` and `skill_choice` on `session.open.request`,
  with the same shapes as on submit.
- **Declared by**: `session.tool_selection` and `session.skill_selection`,
  with `scope: "session"` and `modes: ["session_open"]`, following the
  existing `session.compaction.policy` and `session.reasoning` keys. Each may
  carry `constraints.unexcludable`, under the same rule.
- **Retained**: the choice holds for the session's life. Session state
  reports it as `tool_choice` and `skill_choice`, as it already reports
  `reasoning_level`. A reopen applies the retained choice again. Changing it
  means opening a new session.
- **Combined with a run choice**: where both kinds of key are advertised, a
  run's excluded set is the session's plus the run's. A run choice cannot
  re-enable what the session excluded.
- **Refused** like the run-scoped keys: an unadvertised key is
  `unsupported_feature`, and an unsatisfiable filter is refused before the
  session opens.

Pi and Copilot CLI have per-name tool controls. The pinned skill probes found
no session-local name denylist that covers every skill the adapters can load.
Claude Code's `skillOverrides` covers project skills but leaves plugin skills
enabled. Pi selects individual skill files by path and excludes paths in
settings. Both adapters leave `session.skill_selection` unadvertised.

## Pull requests, in order

Each builds and passes alone. Sizes are estimates of production lines, to be
re-split past about 200.

A harness's corpus is shared: the Zig, Go and Rust adapters each replay every
case byte for byte. So an adapter change that alters any case's expected
output lands in all three trees in one PR. Each such PR also bumps
`capability_revision` and `zig_capability_revision` in its
`harnesses/<id>.json`, and updates any floor corpus replayed with the
current revision (for Codex, `codex-appserver-0.167.2`, via
`TestCodexEvidenceFloor`). These three-tree PRs are the only ones allowed
past the size target, and each carries one feature.

Protocol, schema, validators and the reference adapter, in every tree:

1. Go: the schema for `skills.list`, `skill_choice` (submit and open
   message) and `constraints.unexcludable`; Go `protocol/` types; validator
   rules; fixtures for each refusal; the memory adapter executing both with
   `adaptertest` coverage; and `clients/ts` types (about 200; split skills
   from `unexcludable` if larger). This is `+skills` steps 1 and 2.
2. Rust: the same in `protocol`, `validation` and the memory adapter
   (about 180).
3. Zig: the same (about 200).
4. Hubs: the `skills` stdio op and HTTP route in the Zig, Go and Rust hubs,
   `Session.Skills`, `clients/ts` `skills()`, and the
   `drafts/agent-service.md` rows (one PR per tree, about 120 each).

Codex, the reference implementation:

5. Probe, ledger only: show on the pinned binary that `thread/resume` with a
   new `config` changes the next turn's MCP tools and skills, which skill
   scopes `skills.config` can disable, and whether `skills/list` reflects a
   thread's `skills.config`. This gates 8 and 9. If it fails,
   revise this design first.
   Done: a loaded thread kept its old `config`, an unloaded one applied the
   new one, and `skills/list` did not reflect it. Steps 8 and 9 use the
   unload reattach above instead.
6. Go and Rust Codex adapters send `mcp_servers` in `config` (about 80 each;
   no corpus case attaches a source, so no case changes).
7. All three trees: `action.tools.list` and `source` on attributed MCP calls.
8. All three trees: `run.tool_selection` with `unexcludable`, plus the
   decision amending Decisions 0005, 0022 and 0023, citing its corpus cases.
   For an open message with a tool choice, discover MCP names in a separate
   ephemeral thread with the exact open configuration, including private MCP
   sources. Stop discovery without running a turn, then start the session's
   real thread with the resulting filters. An incomplete discovery fails the
   open before the real thread starts.
   Cases: the four-step reattach, with `thread/resume` whose `config`
   carries the raw name, then a run in which the excluded MCP tool is never
   offered or called; a timed-out close that fails the run while the thread
   stays listed, then a late `thread/closed` and a next run whose
   unsubscribe reports `notLoaded` and which resumes and starts; the same
   timeout, then a next run whose unsubscribe reports `notSubscribed`, which
   waits for nothing and fails or resumes on the loaded list alone; and a
   failed resume, then a next run whose unsubscribe reports `notLoaded` and
   which resumes and starts; an open message with a choice, whose
   `thread/start` `config` carries it and whose run starts without a
   reattach; and a first run after a plain open with a choice, which fails
   before `turn/start` with no unload.
9. All three trees: `skills.list`, and `run.skill_selection` at `degraded`
   on the same reattach. This is `+skills` step 3. Cases: a run excluding a
   skill, whose resume `config` disables it and whose `skills.list` shows it
   disabled while native `skills/list` still reports it enabled, under a
   descriptor whose `reason` says earlier skill instructions stay in history;
   a later run with no `skill_choice` that reattaches with the skill enabled;
   and `skills.list` between runs showing the harness's own value.
10. The decision graduating `+skills`, citing PR 1's fixtures and PR 9's
    corpus. This is step 4.

The other harnesses that work per run, each after its own ledger probe, one
key per PR, all three trees:

11. Claude Code: `skills.list`, only if a probe on the pinned binary finds a
    usable skill listing (names, descriptions, enabled state).
12. OpenCode: `skills.list` from `skill.list`; then tools, if its probe
    finds a listing and a per-run switch.
13. oxap's own loop: `run.tool_selection`, filtering its own registry.
14. Hermes, DeepSeek harness and ACP: whatever their probes prove can be
    done per run.

The session-scoped unit, after all of the above:

15. Go, then Rust, then Zig (one PR each): `tool_choice` and `skill_choice`
    on `session.open.request`, the `session.tool_selection` and
    `session.skill_selection` keys, the state fields, validator rules,
    fixtures, and the memory adapter executing them. Go's PR carries the
    decision amending the deferral in Decisions 0021 and 0022.

The start-only harnesses, each after its own probe, all three trees:

16. Pi: `session.tool_selection` from `--tools` / `--exclude-tools`.
17. Copilot CLI: `session.tool_selection` from `session.create.tools`
    (`availableTools` or `excludedTools`) at session open. The reviewed change
    to this step follows the [pinned probe](../../research/copilot-cli-v1.0.114-mapping.md#session-open-tool-selection),
    which showed the original launch flags affect prompt mode only.
18. Claude Code and Pi skills: the [Claude Code probe](../../research/claude-code-agent-sdk-2.1.330-mapping.md#session-open-skill-selection)
    and [Pi probe](../../research/pi-v1.6.0-mapping.md#session-open-skill-selection)
    found partial controls. Neither adapter can apply the session skill denylist.

HyperNeo, last, each after an oxap release carrying what it reads:

19. List MCP sources by `protocol === "mcp"`, not `kind === "mcp"`: the hub
    reports `kind: "remote"`, so the panel's MCP list is empty today.
20. Read tools and skills, passing `allow_degraded_features` for a degraded
    key. Its hub reader takes only string inputs today and must accept that
    array.
21. Send choices: lift the `harness_unsupported` refusal where a selection
    key is advertised. Where a `run.*` key is, send on every submit and on an
    open carrying a message: `tool_choice.disallowed` with the listed tools
    of every MCP source turned off, and `skill_choice.disallowed` with every
    skill turned off, never on a steer; the choice reports `next_query`.
    Where only a `session.*` key is, send them on `session.open.request`; a
    change to an open session reports `restart_required`. Both values
    already exist in HyperNeo. Show no off-switch for `unexcludable` names.

## Not verified

PR 5's probe on 0.171.0 showed that the overrides change the next model
request only after an unload, and that repo, user and system skills can be
disabled; it set the unload delay in `config.toml`. Rerunning it with the
`-c` launch override instead gave the same results; after each confirmed
close, `thread/loaded/list` omitted the thread and a second unsubscribe
reported `notLoaded`. On a thread with no turn, the same unload left
`thread/resume` refused with `no rollout found`, while a `thread/start`
with the restricted `config` offered only the control tool and no skills in
its first request. The `notSubscribed` path and a timed-out close were
not reproduced; their status comes from the generated schema. The admin skill scope is
untested, and whether a model can still use a skill described in history,
or read its file directly, is not established. The "not recorded" cells are
unprobed. Line counts are estimates.
