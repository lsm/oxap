# Design: list and choose a session's tools and skills

## 摘要

让 oxap 会话支持最常用的两件事：列出会话能用的工具和技能，并选择会话用哪些。
工具不需要新协议：`action.tools.list` 和 `tool_choice` 早已定稿，只是 Codex 适配器没有实现。
技能需要一个很小的新单元：`skills.list` 用来列出，`skill_choice` 用来选择，形状照抄 `tool_choice`。
Codex app-server 0.171 原生就有这三样：`mcpServerStatus/list`、`skills/list`，以及 `thread/start` 上按会话生效的 `config` 覆盖。
HyperNeo 端只读这些新能力，并复用现有的工具面板和 `session.tools.setChoice`。
共 7 个小 PR：oxap 4 个，HyperNeo 3 个，顺序见文末。

Status: design, not implemented. Written 2026-12-02.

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
  It is judged against the session catalog
  ([Decision 0024](../../decisions/0024-the-filter-judges-the-session-catalog.md)).
- The hub's stdio `tools` op already forwards the list request.

In Codex app-server 0.171.0 (checked against the pinned binary's generated
schema and by driving it with a throwaway `CODEX_HOME`):

- `mcpServerStatus/list {threadId}` returns each MCP server of a thread with
  its tools (`name`, `description`, `inputSchema`). No method lists Codex's
  built-in tools: the only client request naming a tool is
  `mcpServer/tool/call`.
- `skills/list {cwds}` returns `name`, `description`, `enabled`, `scope`
  (`user`, `repo`, `system`, `admin`) and `path`.
- `thread/start` and `thread/resume` take a free `config` override, which the
  adapter already uses for `mcp_servers`. The override is parsed strictly:
  `skills.config: [{name, enabled: false}]` and
  `mcp_servers.<name>.enabled_tools` were accepted, and `skills.config: "nope"`
  was refused with `invalid type ... in skills.config`.
- `skills/config/write` exists but writes the user's global config. It is not
  used.

Other harnesses list skills natively too: the Claude Agent SDK's init carries
`skills`, and OpenCode has `skill.list` (see their ledgers in `research/`).
That is three independent implementations, past Decision 0003's bar.

## Design

### Tools: implement what is already specified

The Codex adapter:

1. Advertises `action.tools.list` at `degraded`, with the reason "MCP tools
   only; this pin does not enumerate built-in tools". It answers from
   `mcpServerStatus/list {threadId}`. Each tool keeps the name the adapter
   already puts on `action.call.*` for that MCP tool. Its `source` is the
   server's id, and every server appears in `sources`.
2. Advertises `run.tool_selection` at `native` with `scope: "session"`. A
   filter becomes per-server `enabled_tools` (from `allowed`) or
   `disabled_tools` (from `disallowed`) in the `config` the adapter already
   sends. A changed filter is applied by `thread/resume` with the new `config`
   before the next `turn/start`. The run it was submitted with is the first
   run under it.

A name outside the listed catalog is still `unsatisfiable`, so a filter cannot
name a built-in tool. That matches what the listing shows.

### Skills: one small unit, `+skills`

Two additions, both copied from shapes that already exist:

- **`skills.list.request` / `skills.list.response`**, gated by capability key
  `skills.list`. The request carries `session_id`. The response carries
  `skills: [{ name, description, enabled }]`. `name` is unique within a
  session. `enabled` is the effective value after the session's skill policy.
  No path, scope or file content goes on the wire.
- **`skill_choice` on `session.message.submit.request`**, gated by
  `run.skill_selection`. It has exactly the shape and gate rules of
  `tool_choice`: `{allowed}` or `{disallowed}`, a `scope` of `run` or
  `session`, `unsupported_feature` when the key is not advertised,
  `capability_degraded` when it is degraded and not allowed, and
  `unsatisfiable` for a name outside `skills.list`.

The Codex adapter answers `skills.list` from `skills/list {cwds: [session
directory]}`, with `enabled` adjusted by the session's policy. It advertises
`run.skill_selection` with `scope: "session"`, and applies it as
`skills.config` in the same `config` and the same `thread/resume` as the tool
filter. The hub gains one stdio op, `skills`, which forwards the list request
the way `tools` does.

Not included: skill installation, skill content, per-run skill invocation,
and skills for other adapters. Each adapter keeps not advertising the keys
until it implements them.

### HyperNeo

- When `action.tools.list` is advertised at any level above `unavailable`,
  read the `tools` op (today it is read only at `native` or `emulated`). List
  MCP sources by `protocol === "mcp"`, not `kind === "mcp"`. The hub reports
  `kind: "remote"`, so the panel's MCP list is empty today.
- When `skills.list` is advertised, read the new `skills` op into the same
  init message's `skills`, which the inventory already shows.
- When `run.tool_selection` or `run.skill_selection` is advertised, stop
  refusing oxap choices with `harness_unsupported`. For an oxap session,
  `mcp:<id>` names a source id from the tool listing, and `skill:<name>` names
  a skill from `skills.list`. On the next submit, send `tool_choice.disallowed`
  with the listed tools of every source turned off, and
  `skill_choice.disallowed` with every skill turned off. The choice reports
  `next_query`, a value HyperNeo already has.

## Pull requests, in order

oxap:

1. Decision and wire for `+skills`: a decision amending 0003, the schema,
   `protocol/` in Go, Rust and Zig, the three validators, fixtures for each
   refusal, and `clients/ts`. Split by tree if it passes the size limit.
2. Zig Codex adapter and hub: `action.tools.list` from `mcpServerStatus/list`,
   with a ledger entry and corpus.
3. Zig Codex adapter: `run.tool_selection` and `run.skill_selection` through
   `config` and `thread/resume`, plus `skills.list` and the hub `skills` op.
   First, record in the ledger a pinned-binary probe showing that a
   `thread/resume` with a new `config` changes the next turn's tools and
   skills. If it does not, revise this design before building: selection
   would then apply only at open and reopen, and HyperNeo would report
   `restart_required`.
4. Go and Rust Codex adapters: the same, against the same corpus.

HyperNeo (after oxap 2 and 3 are released):

5. Read tools at `degraded`, and list MCP sources by `protocol`. This is a fix
   that is visible today.
6. Read `skills` into the inventory.
7. Send `tool_choice` and `skill_choice` from session choices on oxap sessions.

## Not verified

The probe confirmed that Codex accepts the per-thread `config` overrides. It
did not confirm that they change what a running turn sees, because that needs
a model call. PR 3's first step is that check.
