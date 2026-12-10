# Decision 0073: Skills Catalog and Run Selection

Status: accepted 2026-12-04 (reference execution, validator fixtures, and
pinned Codex app-server evidence)
Date: 2026-12-04
Protocol: `oxap` version `0.1`
Profile: `oxap.agent-control-core`
Unit: `skills` (claim term `+skills`)
Gated by: [Decision 0003](0003-staged-unit-graduation.md)
Design: [Session tools and skills](../docs/design/session-tools-and-skills.md)

## Decision

`+skills` is executable. `skills.list` gates a session catalog with a
capability revision and unique skill names. Each entry carries the name,
description, and effective enabled state. The catalog shows the harness's
setting between runs and applies the started run's exclusions during that run.
Paths, scopes, and file contents stay private.

`run.skill_selection` gates `skill_choice.disallowed` on a submit or the message
in a compound open. The choice applies before the first turn of the admitted
run, including after dequeue. Steer refuses the choice, and an unmatched
denylist name is accepted. A later run with no choice uses the harness's
settings. Listing and selection each require their own capability, with
per-request opt-in for degraded support. An unadvertised operation is refused
with `unsupported_feature`. A degraded operation without opt-in is refused
with `capability_degraded`. Each refusal names its capability. An advertised
listing that clears the gate is served. Selection discloses `scope: "run"`
and honors any `constraints.unexcludable` it declares under
[Decision 0072](0072-run-tool-selection-discloses-unexcludable-tools.md).

This decision adopts the [skill validator rules](../drafts/validator-rules/0073-skills-catalog-and-run-selection.md).
Their existing IDs stay stable for fixture references.

## Evidence

- [The protocol fixtures](../fixtures/manifest.json) register the `skills` unit.
  [Catalog opt-in](../fixtures/valid/skills-list-degraded-optin.json) and
  [applied choice](../fixtures/valid/skill-choice-applied.json) cover the success
  path. The negative fixtures cover [duplicate names](../fixtures/semantic-invalid/skills-list-duplicate-name.json),
  [missing revision](../fixtures/schema-invalid/skills-list-missing-revision.json),
  [allowlists](../fixtures/schema-invalid/skill-choice-allowlist.json), and
  [admission without applying the choice](../fixtures/semantic-invalid/skill-choice-unapplied.json).
  The memory adapter executes the catalog and choice deterministically.
- [The pinned Codex corpus](../fixtures/adapters/codex-appserver-0.171.0-oxap-writes/skill-selection.json)
  checks native listing and degraded run selection in the Go, Rust, and Zig
  hubs. During an excluded run, the effective catalog shows the skill disabled
  even while native `skills/list` reports it enabled. The next plain run restores
  it. The [live journey](../.claude/skills/verify/journeys/codex-run-skill-selection.md)
  observes the same change in the model's current instructions and confirms that
  earlier skill instructions remain in conversation history.

## Limits

Codex selection stays `degraded`. A changed policy on a saved thread uses
unload and reattach. A first-run choice must ride the open message. This unit
covers selection for a run. Session-scoped choice, allowlists, installing or
editing skills, and invoking a skill remain outside it.
