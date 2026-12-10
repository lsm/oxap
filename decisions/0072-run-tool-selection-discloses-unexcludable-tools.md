# 0072. Run tool selection discloses unexcludable tools

Accepted in the [session tools and skills design](../docs/design/session-tools-and-skills.md).
Amends Decisions [0005](0005-run-controls.md),
[0022](0022-tool-choice-is-a-filter-here-and-a-mode-there.md), and
[0023](0023-a-denylist-does-not-assert-the-catalog.md).

A selection capability can disclose `constraints.unexcludable`. An allowlist
must include every name in that constraint, and a denylist must omit every
one. The declared names count as catalog entries. An unknown allowlist name
still makes a choice unsatisfiable when the catalog is known, and an unknown
denylist name still matches nothing.

Codex declares twelve built-ins under its degraded run selection capability.
A choice only controls MCP tools, and applies before the run's first turn.
The adapter applies changed filters by unloading and resuming the same native
thread. For a compound open it reads the raw tool names on a separate
ephemeral thread with the exact opening configuration, then starts the bound
thread with the filters. It refuses a changed first-turn policy after a plain
open because the native thread has no rollout to resume.

The [shared native write corpus](../fixtures/adapters/codex-appserver-0.171.0-oxap-writes/tool-selection.json)
pins the preflight, raw names, close timing and recovery after a stale load or
failed resume. The [real hub journey](../.claude/skills/verify/journeys/codex-run-tool-selection.md)
checks which tools Codex offers on each run.
