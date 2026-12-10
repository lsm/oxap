# Decision 0074: Session Tool and Skill Selection

Status: accepted by the [signed design](../docs/design/session-tools-and-skills.md#later-unit-session-scoped-choice)
Protocol: `oxap` version `0.2`
Profile: `oxap.agent-control-core`
Amends: [Decision 0021](0021-a-tool-policy-says-whether-it-outlives-its-run.md) and [Decision 0022](0022-tool-choice-is-a-filter-here-and-a-mode-there.md)

## Decision

`session.tool_selection` and `session.skill_selection` gate `tool_choice`
and `skill_choice` on `session.open.request`. The capabilities disclose
`scope: "session"` and `modes: ["session_open"]`. Their filter shapes,
degraded opt-in and `constraints.unexcludable` rules match the run keys.

An admitted open reports the retained choice in session state. A reopen
reports and reapplies the same choice. A caller opens a new session to
change it. Endpoints refuse unadvertised or unsatisfiable opening choices
before admission.

Session and run exclusions combine by union. A run can narrow selection
for its lifetime. Session state continues to report the opening choices,
and the skill catalog reports the effective result of both choices.

This amendment lifts the deferral for an opening restriction with a
retained state field. Live mutation of session policy remains deferred.
