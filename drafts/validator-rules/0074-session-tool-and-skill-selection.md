# Session tool and skill selection

Rules adopted by [Decision 0074](../../decisions/0074-session-tool-and-skill-selection.md#decision).

| id | rule | lines | code | Go | Zig | Rust |
| --- | --- | --- | --- | --- | --- | --- |
| `0074#decision/1` | Session state MUST report the retained opening tool and skill choices, including after reopen. | 0074 § Decision | `session_state_mismatch` | `settings.go:observeSessionSelection` | `semantic.zig:openResponse` | `state/controls.rs:observe_session_selection` |
| `0074#decision/2` | An opening choice that excludes an unexcludable name MUST receive a refusal before the session opens. | 0074 § Decision | `unsatisfiable_control` | `settings.go:sessionSelectionDefect` | `semantic.zig:selectionGate` | `state/controls.rs:opening_selection_defect` |
| `0074#decision/3` | The skill catalog MUST report every skill excluded by the session or started run as disabled. | 0074 § Decision | `unapplied_control` | `skills.go:skillsListResponse` | `semantic.zig:checkSkillsList` | `state/controls.rs:check_skills_list` |
| `0074#decision/4` | Advertised session selection MUST disclose session scope and the session_open mode. | 0074 § Decision | `undisclosed_selection_scope` | `controls.go:checkSelectionModes` | `semantic.zig:checkAttachModes` | `state/controls.rs:check_selection_modes` |
