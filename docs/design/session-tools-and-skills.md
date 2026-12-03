# Design: list and choose a session's tools and skills

Status: design, not implemented. Written 2026-12-02, revised twice the same
day after review.

## Problem

A control layer showing an oxap session can't list that session's tools or
skills, and it can't choose them. With the Codex adapter at its current pin,
the capability descriptor has no `action.tools.list`, it reports
`run.tool_selection` as `unavailable`, and session state names attached
sources (`kind: "remote"`, `protocol: "mcp"`) but no individual tools. There is
no skills surface at all.
[Decision 0003](../../decisions/0003-staged-unit-graduation.md) kept skills off
the wire "until two or more independent implementations need one".

HyperNeo's tools panel (`ToolsModal`, `SessionToolChoices`) already lists
`tools`, `skills` and `mcpServers` for its Claude sessions, and toggles
`skill:<name>` and `mcp:<server>` choices. For an oxap session it shows only
what the hub reports, and it refuses every choice with `harness_unsupported`.

## What already exists

In the protocol (no change needed for tools):

- `action.tools.list.request` / `.response`: the session's catalog, each tool
  attributed to a `source` the same response declares
  ([Decision 0008](../../decisions/0008-tool-sources.md),
  [Decision 0048](../../decisions/0048-a-provided-tool-names-a-source-when-tools-are-listed.md)).
- `tool_choice` on `session.message.submit.request`, as `{allowed}` or
  `{disallowed}`. It is gated by `run.tool_selection`, whose `scope` is `run`
  or `session`
  ([Decision 0022](../../decisions/0022-tool-choice-is-a-filter-here-and-a-mode-there.md)).
  A tool the filter excludes may not be called. An `allowed` name the catalog
  does not list is `unsatisfiable`. A `disallowed` name is never a defect,
  listed or not ([Decision 0023](../../decisions/0023-a-denylist-does-not-assert-the-catalog.md)).
- The hub's stdio `tools` op forwards the list request. For a feature
  advertised `degraded` it needs `allow_degraded_features` as an array of
  feature keys, or it refuses with `capability_degraded`.

In Codex app-server 0.171.0 (checked against the pinned binary's generated
schema, its source at the release tag, and by driving it with a throwaway
`CODEX_HOME`):

- `mcpServerStatus/list {threadId}` returns each MCP server of a thread with
  its tools (`name`, `description`, `inputSchema`).
- No method lists Codex's built-in tools. The only client request naming a
  tool is `mcpServer/tool/call`.
- `thread/start` and `thread/resume` take a free `config` override. The Zig
  adapter already sends `mcp_servers` in it. The Go adapter sends only
  reasoning and compaction settings, and the Rust adapter sends no
  `mcp_servers`. The override is parsed strictly:
  `skills.config: [{name, enabled: false}]` and
  `mcp_servers.<name>.enabled_tools` were accepted, and `skills.config: "nope"`
  was refused with `invalid type ... in skills.config`.
- Per server, `enabled_tools` and `disabled_tools` filter that server's MCP
  tools. Nothing filters built-in tools by name. A few built-ins have a
  feature flag (`shell_tool`, `view_image`, `memories`) or a `tools.*` setting
  (`web_search`, `update_plan`), but others, such as file edits
  (`apply_patch`), have none, and the set changes between releases.
- `skills/list {cwds}` returns `name`, `description`, `enabled`, `scope`
  and `path`. `skills.config` disables a skill by name.
- `skills/config/write` exists but writes the user's global config. It is not
  used.

Other harnesses list skills natively too: the Claude Agent SDK's init carries
`skills`, and OpenCode has `skill.list` (see their ledgers in `research/`).
That is three independent implementations, past Decision 0003's bar.

## What Codex can and cannot restrict

The adapter already names every call it reports: an MCP call is
`mcp.<server>.<tool>`, a command is `codex.command`, a file change is
`codex.file_change`, a sub-agent's activity is `codex.subagent.activity`, and
a collaboration call is `codex.collab.<tool>`. At this pin `<tool>` is one of
the nine values of Codex's `CollabAgentTool` enum (`spawnAgent`, `sendInput`,
`resumeAgent`, `wait`, `closeAgent`, `sendMessage`, `followupTask`,
`interruptAgent`, `listAgents`). Every name outside `mcp.*` is a built-in
below.

| | Listed | Can be turned off per session | A `disallowed` name for it is |
| --- | --- | --- | --- |
| MCP tool of a listed server | yes | yes, by name | accepted and enforced |
| Built-in: `codex.command`, `codex.file_change`, `codex.subagent.activity`, the nine `codex.collab.*` | no | no switch this design maps | refused `unsatisfiable` |
| Any other name, or an unlisted server | no | nothing to turn off | accepted; it matches nothing (Decision 0023) |
| Skill | yes | yes, by name | accepted and enforced |

So an allowlist ("only these tools") cannot be honored, because the built-in
tools stay callable whatever it says. A denylist can be honored only for
MCP tools. Some
built-ins do have a switch (`features.shell_tool`, `tools.web_search`), but
none is proven to remove the tool the adapter reports, so none is mapped here.
A later change may map one after a ledger probe shows it works.

## The other adapters

What each adapter's current Zig descriptor advertises, and what its
`research/` ledgers record the harness can do. "Not recorded" means no ledger
of that harness shows it, not that the harness lacks it.

| Adapter | List tools | List skills | Turn a tool off | Turn a skill off | In v1 |
| --- | --- | --- | --- | --- | --- |
| Codex app-server | MCP tools via `mcpServerStatus/list` | `skills/list` | MCP tools via per-thread `config`; built-ins not possible | `skills.config` per thread | everything in this design |
| Claude Code | already advertised, `degraded`, from `system/init` | `system/init` carries `skills` (2.1.288 ledger) | already advertised: `run.tool_selection` `emulated`, any tool, by a `PreToolUse` hook | not recorded | unchanged |
| oxap's own loop | already advertised, `native` | none; the loop has no skills | not advertised | n/a | unchanged |
| Pi | not recorded | not recorded | `--tools` / `--exclude-tools` at process start only (1.0.4 ledger) | not recorded | unchanged |
| OpenCode | not recorded | `skill.list` (recorded at 1.18.29, an older pin) | not recorded | not recorded | unchanged |
| Hermes | session info lists `tools` (recorded at 2026.8.31, an older pin) | session info lists `skills` (same) | not recorded | not recorded | unchanged |
| DeepSeek harness | not recorded | not recorded | not recorded | not recorded | unchanged |
| Copilot CLI | not recorded | not recorded | not recorded | not recorded | unchanged |
| ACP | not possible: ACP proves no tool catalog (ledger) | not recorded | not recorded | not recorded | unchanged |

v1 changes only the Codex adapter. Every other adapter keeps its current
descriptor and adopts the same keys later, each behind its own ledger probe.
`action.tools.list` and `skills.list` are advertised `degraded` when the
listing is partial. `run.tool_selection` and `run.skill_selection` publish in
`constraints.unexcludable` whatever the adapter can list but cannot turn off.
A harness that can turn off tools only at process start, like Pi, cannot
honour a run-scoped filter, so it stays unadvertised until a session-scoped
control exists. Claude already ships both tool keys, and could list
skills from `system/init` with no new mechanism.

## Design

### Tools: implement what is already specified, narrowly

The Codex adapter:

1. Advertises `action.tools.list` at `degraded`, with the reason "MCP tools
   only; built-in tools are not listed". It answers from
   `mcpServerStatus/list {threadId}`. Each tool keeps the name the adapter
   already puts on `action.call.*` for that MCP tool. Its `source` is the
   server's id, and every server appears in `sources`, including every
   source the open attached, described exactly as the open published it.
   An MCP `action.call.*` payload carries `source` exactly when the catalog
   in force attributes the tool, as Decision 0008 says: after this session
   has served a listing, the listing's attribution; before that, only a
   source the open attached; otherwise none. A user-configured server that
   nothing has declared gets no `source` until a listing names it. Neither
   Codex adapter sets `source` today, so after a listing the validators
   would raise `unattributed_call` (rule 0008/10); before one, a blanket
   `source` would raise `unmatched_tool_source`.
2. Advertises `run.tool_selection` at `degraded`, `scope: "run"`, with
   `constraints.unexcludable` naming all twelve built-ins above (see the rule
   below):
   - A listed MCP tool `mcp.<server>.<tool>` that the policy excludes goes
     into that server's `disabled_tools`, in the `config` the Zig adapter
     already sends.
   - Any `allowed` list, and a `disallowed` name in `unexcludable`, is
     refused `unsatisfiable` with the offending entry.
   - Any other `disallowed` name matches no tool this endpoint can call, so
     it is accepted with no effect, per Decision 0023.

Selection is run-scoped, so nothing is retained and session state gains no
field. Decision 0021 already defines this as the only behaviour of a tool
policy with no retained state: it applies to the run that carried it.
Session scope stays deferred, as Decision 0022 left it. Timing:

- The policy applies to the run its submission starts or queues. A queued
  run gets its policy when it is dequeued, not when it is submitted.
- A submission with no `tool_choice` runs with nothing excluded.
- When a run starts, the adapter compares its policy with the `config` the
  native thread was last attached with. If they differ, it calls
  `thread/resume` with the new `config` before `turn/start`. Queued runs may
  wait behind it (Decision 0007), but at most one run is started at a time,
  so no turn is in flight at that point.
- If that `thread/resume` fails, the run fails before `turn/start`, so no
  run ever executes under a weaker policy than it was admitted with. The
  thread's last-attached `config` stays the previous one, and the next run
  is compared against that.
- A steer carries no run controls (Decision 0013): one carrying
  `tool_choice` is refused before admission, and the running run keeps the
  policy it was admitted with.

Because both keys are `degraded`, a caller only gets them by naming them in
`allow_degraded_features`. The opt-in admits a narrower catalog. It never
admits a filter the endpoint does not enforce.

This needs one rule, in a decision amending Decisions 0005, 0022 and 0023.
Decision 0005 requires an endpoint's limits to be machine-readable, so the
refusal is checkable in both directions, as `fixed_result` already is:

- `FeatureSupport.constraints` gains `unexcludable`: the names of tools the
  session can call but the endpoint cannot exclude. It may be advertised on
  `run.tool_selection` and on `run.skill_selection`.
- While `unexcludable` is non-empty, any `allowed` list is unsatisfiable,
  because the tools it names stay callable whatever the list says. A
  `disallowed` name that is in `unexcludable` is unsatisfiable. Decision
  0023's tolerance still covers names that match nothing.

This does not contradict Decision 0023. Its catalog check applies to names
a client puts in a policy, judged against the tools the endpoint lists.
`unexcludable` names are never requested of the client: the endpoint
advertises them in its capability, so no client has to name an unlisted tool
to satisfy any rule. A client that writes no `allowed` list and no
unexcludable name is never refused.
- All three validators (Go, Rust, Zig) read the member and extend their
  satisfiability check with it. Without that, their
  `unsatisfiable_control` diagnostic would flag the endpoint's correct
  refusal. A refusal of a policy that violates no constraint is still that
  diagnostic.

The same decision records the Codex adapter's ledger evidence, which Decision
0005 requires before `tool_choice` becomes executable on a harness.

### Skills: one small unit, `+skills`

- **`skills.list.request` / `skills.list.response`**, gated by capability key
  `skills.list`, shaped like `action.tools.list`. The request carries
  `session_id` and `allow_degraded_features`, so a `degraded` listing can be
  consented to. The response envelope requires `capability_revision`, like
  `models.response` and `action.tools.list.response`, so a client can pair
  the listing with a descriptor. Its payload carries
  `skills: [{ name, description, enabled }]`. `name` is unique within a
  session. `enabled` is the harness's own value when no run is started. While
  a run is started, it is that value with the run's `skill_choice` applied.
  Nothing is retained between runs. No path, scope or file content goes on
  the wire.
- **`skill_choice` on `session.message.submit.request` and on the open
  message**, the two places `tool_choice` already rides, gated by
  `run.skill_selection`, with `scope: "run"` only, timed exactly as the tool
  filter above. Like every run control, it is refused on a steer before
  admission. It carries
  `disallowed` only, because turning skills off is all the control layer
  needs and all a harness has to prove. Gate rules follow `tool_choice`:
  `unsupported_feature` when the key is not advertised, `capability_degraded`
  when it is degraded and not opted into. As with a tool denylist, a
  `disallowed` name that matches no skill is accepted with no effect, and a
  name in the key's `constraints.unexcludable` is refused `unsatisfiable`.

The Codex adapter answers `skills.list` from `skills/list {cwds: [session
directory]}`, with `enabled` adjusted by the session's policy. It advertises
`run.skill_selection` at `native`, `scope: "run"`, and applies it as
`skills.config` entries with `enabled: false`, in the same `config` and the
same `thread/resume` as the tool filter.

The memory reference adapter executes the unit, as Decision 0003 requires
before anything else: it lists a fixed set of scripted skills, reports
`enabled` by the same rule, and applies `skill_choice.disallowed`
deterministically, with the refusals above.

Every hub surface that carries `tools` also carries `skills`, since Decision
0003 does not count a unit finished while a surface cannot express it:
a stdio op `skills`, an HTTP route `GET /sessions/{id}/skills` in each hub
tree, `Session.Skills` in `go/client`, `skills()` in `clients/ts`, and rows
in `drafts/agent-service.md` naming the pinning tests.

Not included: allowlists for skills, skill installation, skill content,
per-run skill invocation, built-in tool switches, and skills for other
adapters. Each adapter keeps not advertising the keys until it implements
them.

### HyperNeo

- Read the `tools` op when `action.tools.list` is advertised above
  `unavailable`, passing `allow_degraded_features: ["action.tools.list"]` when
  it is `degraded`. The hub reader today takes only string inputs, so it needs
  to accept that array.
- List MCP sources by `protocol === "mcp"`, not `kind === "mcp"`. The hub
  reports `kind: "remote"`, so the panel's MCP list is empty today.
- When `skills.list` is advertised, read the new `skills` op into the same
  init message's `skills`, which the inventory already shows.
- When `run.tool_selection` or `run.skill_selection` is advertised, stop
  refusing oxap choices with `harness_unsupported`, but only for turning
  things off. For an oxap session, `mcp:<id>` names a source id from the tool
  listing, and `skill:<name>` names a skill from `skills.list`. On every
  submit, and on an open that carries a message, send `tool_choice.disallowed` with the listed tools of every source
  turned off, and `skill_choice.disallowed` with every skill turned off, with
  each degraded key in `allow_degraded_features`. HyperNeo already stores
  the choices, so repeating them per run costs nothing. A steer carries
  neither. The choice reports
  `next_query`, a value HyperNeo already has. Built-in tools show no toggle.

## Pull requests, in order

Each builds and passes alone. Sizes are estimates of production lines, to be
re-split if one grows past about 200.

The Codex corpus is shared: the Zig, Go and Rust adapters each replay every
case byte for byte (`corpus_test.go` in Go, `tests/corpus.rs` in Rust). So a
Codex change that alters any case's expected output lands in all three
adapters in one PR, or no tree's CI passes. PRs 5, 7 and 8 are therefore
three-tree PRs, and the only ones allowed past the size target. Each is kept
to one feature to stay reviewable. Each of them also changes the Codex
descriptor, so each bumps `capability_revision` and
`zig_capability_revision` in `harnesses/codex-app-server.json`. It also
updates the floor corpus (`codex-appserver-0.167.2`), which Go replays
through the current adapter with the current revision
(`TestCodexEvidenceFloor`).

oxap:

1. Probe, ledger only: on the pinned binary, show that `thread/resume` with a
   new `config` changes the next turn's MCP tools and skills, and that
   `skills.config` disables a `system`-scope skill by name. This gates PRs
   7 and 8. If it fails, revise this design first: selection would apply only
   at open and reopen, and HyperNeo would report `restart_required`.
2. `+skills` steps 1 and 2 of Decision 0003, landing together: the schema
   (`skill_choice` on both the submit request and the open message),
   Go `protocol/` types, the Go memory adapter's execution with
   `adaptertest` coverage, the validator, fixtures for each refusal, and
   `clients/ts` (about 200). No decision yet.
3. Rust `protocol`, memory adapter and validator for `+skills` (about 150).
4. Zig `protocol`, memory adapter and validator for `+skills` (about 180).
4a. Go Codex adapter: send `mcp_servers` in its `config`, which it does not
    do today (about 80). PR 4b does the same for Rust. Neither changes any
    corpus case, because no existing case attaches a source.
5. Codex adapters in Zig, Go and Rust together: degraded `action.tools.list`
   from `mcpServerStatus/list`, and `source` on MCP calls the catalog in
   force attributes, with a ledger entry and the updated and new corpus
   cases (about 120 per tree).
6. `constraints.unexcludable`: the schema member, the Go validator rule and
   fixtures (about 80). PRs 6a and 6b do the Rust and Zig validators (about
   60 each).
7. Codex adapters in all three trees together: degraded run-scoped
   `run.tool_selection` with `unexcludable`, with corpus cases, plus the
   decision amending Decisions 0005, 0022 and 0023, citing those cases
   (about 100 per tree).
8. Codex adapters in all three trees together: `skills.list` and
   `run.skill_selection`, with corpus cases, plus the Zig hub's `skills`
   stdio op and HTTP route (about 120 per tree). This is `+skills` step 3.
9. Go hub and clients: the `skills` stdio op and HTTP route, `Session.Skills`,
   `clients/ts` `skills()`, and the `drafts/agent-service.md` rows (about
   150). Rust hub: the same, in PR 9b.
10. The decision graduating `+skills`, citing PR 2's fixtures and PR 8's
    corpus. This is step 4, and it lands last.

HyperNeo:

11. List MCP sources by `protocol`. This fixes a bug visible today and does
    not wait on oxap.
12. Read tools with the degraded opt-in (after an oxap release with PR 5).
13. Read `skills` into the inventory (after a release with PR 8).
14. Send `tool_choice.disallowed` and `skill_choice.disallowed` from session
    choices (after a release with PRs 7 and 8).

## Not verified

The probe confirmed that Codex accepts the per-thread `config` overrides. It
did not confirm that they change what a resumed thread's next turn sees,
because that needs a model call. It also did not check which skill scopes
`skills.config` can disable. PR 1 is that check. Line counts are estimates,
not measured diffs.
