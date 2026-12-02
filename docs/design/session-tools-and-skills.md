# Design: list and choose a session's tools and skills

## 摘要

让 oxap 会话支持最常用的两件事：列出会话能用的工具和技能，并关掉不想要的。
工具不需要新协议：`action.tools.list` 和 `tool_choice` 早已定稿，只是 Codex 适配器没有实现。
但 Codex 只能按会话关掉 MCP 工具，内置工具（shell、改文件等）既列不出来，也关不全。
所以 Codex 的工具列表和工具选择都只能报 `degraded`，而且只接受 `disallowed`（关掉某些），不接受 `allowed`（只用某些）。
技能需要一个很小的新单元：`skills.list` 用来列出，`skill_choice.disallowed` 用来关掉。
HyperNeo 端读这些能力时必须显式声明接受 degraded，然后复用现有的工具面板和 `session.tools.setChoice`。
PR 按树和功能拆小，顺序见文末。

Status: design, not implemented. Written 2026-12-02, revised the same day
after review.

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
- `thread/start` and `thread/resume` take a free `config` override, which the
  adapter already uses for `mcp_servers`. The override is parsed strictly:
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

| | Listed | Can be turned off per session |
| --- | --- | --- |
| MCP tools | yes | yes, by name |
| Built-in tools | no | no (only a version-dependent few, by feature flag; not used here) |
| Skills | yes | yes, by name |

So an allowlist ("only these tools") cannot be honored: every built-in tool
stays available. A denylist of MCP tools can be honored.

## Design

### Tools: implement what is already specified, narrowly

The Codex adapter:

1. Advertises `action.tools.list` at `degraded`, with the reason "MCP tools
   only; built-in tools are not listed". It answers from
   `mcpServerStatus/list {threadId}`. Each tool keeps the name the adapter
   already puts on `action.call.*` for that MCP tool. Its `source` is the
   server's id, and every server appears in `sources`.
2. Advertises `run.tool_selection` at `degraded`, `scope: "session"`, with the
   reason "only listed MCP tools can be excluded; built-in tools stay
   available". It accepts `disallowed` only:
   - `allowed`, including `allowed: []`, is refused `unsatisfiable`, because
     the built-in tools would stay callable.
   - A `disallowed` name that is a listed MCP tool goes into that server's
     `disabled_tools` in the `config` the adapter already sends.
   - Any other `disallowed` name is accepted, per Decision 0023, and has no
     effect. The degraded reason is what tells the caller.
   - A changed filter is applied by `thread/resume` with the new `config`
     before the next `turn/start`.

Because both keys are `degraded`, a caller only gets them by naming them in
`allow_degraded_features`. That opt-in is the caller acknowledging the
reasons above.

### Skills: one small unit, `+skills`

- **`skills.list.request` / `skills.list.response`**, gated by capability key
  `skills.list`. The request carries `session_id`. The response carries
  `skills: [{ name, description, enabled }]`. `name` is unique within a
  session. `enabled` is the effective value after the session's skill policy.
  No path, scope or file content goes on the wire.
- **`skill_choice` on `session.message.submit.request`**, gated by
  `run.skill_selection`, with a `scope` of `run` or `session`. It carries
  `disallowed` only, because turning skills off is all the control layer
  needs and all a harness has to prove. Gate rules follow `tool_choice`:
  `unsupported_feature` when the key is not advertised, `capability_degraded`
  when it is degraded and not opted into. As with a tool denylist, a
  `disallowed` name that is not listed is never a defect.

The Codex adapter answers `skills.list` from `skills/list {cwds: [session
directory]}`, with `enabled` adjusted by the session's policy. It advertises
`run.skill_selection` at `native`, `scope: "session"`, and applies it as
`skills.config` entries with `enabled: false`, in the same `config` and the
same `thread/resume` as the tool filter. The hub gains one stdio op, `skills`,
which forwards the list request the way `tools` does.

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
  listing, and `skill:<name>` names a skill from `skills.list`. On the next
  submit, send `tool_choice.disallowed` with the listed tools of every source
  turned off, and `skill_choice.disallowed` with every skill turned off, with
  each degraded key in `allow_degraded_features`. The choice reports
  `next_query`, a value HyperNeo already has. Built-in tools show no toggle.

## Pull requests, in order

Each builds and passes alone. Sizes are estimates of production lines, to be
re-split if one grows past about 200.

oxap:

1. Probe, ledger only: on the pinned binary, show that `thread/resume` with a
   new `config` changes the next turn's MCP tools and skills. This gates PRs
   6 and 7. If it fails, revise this design first: selection would apply only
   at open and reopen, and HyperNeo would report `restart_required`.
2. Decision for `+skills`, the schema, Go `protocol/` and validator, fixtures
   for each refusal, and `clients/ts` (about 150).
3. Rust `protocol` and validator for `+skills` (about 120).
4. Zig `protocol` and validator for `+skills` (about 150).
5. Zig Codex adapter: degraded `action.tools.list` from `mcpServerStatus/list`,
   with a ledger entry and corpus (about 120).
6. Zig Codex adapter: degraded `run.tool_selection`, `disallowed` only
   (about 100).
7. Zig Codex adapter and hub: `skills.list`, the `skills` op and
   `run.skill_selection` (about 150).
8. Go Codex adapter: PRs 5 to 7, one PR each.
9. Rust Codex adapter: PRs 5 to 7, one PR each.

HyperNeo:

10. List MCP sources by `protocol`. This fixes a bug visible today and does
    not wait on oxap.
11. Read tools with the degraded opt-in (after an oxap release with PR 5).
12. Read `skills` into the inventory (after a release with PR 7).
13. Send `tool_choice.disallowed` and `skill_choice.disallowed` from session
    choices (after a release with PRs 6 and 7).

## Not verified

The probe confirmed that Codex accepts the per-thread `config` overrides. It
did not confirm that they change what a resumed thread's next turn sees,
because that needs a model call. PR 1 is that check.
