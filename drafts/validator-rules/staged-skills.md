# Staged skills

These proposed rows trace to the [session tools and skills design](../../docs/design/session-tools-and-skills.md#the-protocol-model). The graduation decision in implementation step 10 will adopt the rules after native evidence lands.

| id | rule | lines | code | Go | Zig | Rust |
| --- | --- | --- | --- | --- | --- | --- |
| `layered-agent-protocol#staged-skill-discovery-and-selection/1` | A skill list response MUST carry its capability revision. | Design L31–35, proposed | `schema_invalid` | `schema.go` | schema | schema |
| `layered-agent-protocol#staged-skill-discovery-and-selection/2` | A skill list MUST have unique skill names. | Design L35–36, proposed | `duplicate_skill_name` | `skills.go:skillsListResponse` | — | — |
| `layered-agent-protocol#staged-skill-discovery-and-selection/3` | A skill list MUST report a skill excluded by the started run as disabled. | Design L36–38 and L61–71, proposed | `unapplied_control` | `skills.go:skillsListResponse` | — | — |
| `layered-agent-protocol#staged-skill-discovery-and-selection/4` | An unadvertised skill listing MUST be refused with `unsupported_feature` naming `skills.list`. | Design L77–85 and L132–133, proposed | `unavailable_capability` | `toolsources.go:catalogRequest`, `settleToolSourceRefusal` | — | — |
| `layered-agent-protocol#staged-skill-discovery-and-selection/5` | A degraded skill listing without opt-in MUST be refused with `capability_degraded` naming `skills.list`. | Design L129–133, proposed | `degraded_without_optin` | `toolsources.go:catalogRequest`, `settleToolSourceRefusal` | — | — |
| `layered-agent-protocol#staged-skill-discovery-and-selection/6` | An advertised skill listing that satisfies the opt-in gate MUST be served. | Design L31–39 and L128–134, proposed | `unhonoured_capability` | `toolsources.go:settleToolSourceRefusal` | — | — |
| `layered-agent-protocol#staged-skill-discovery-and-selection/7` | An unadvertised skill selection MUST be refused with `unsupported_feature` naming `run.skill_selection`. | Design L77–85 and L132–133, proposed | `unavailable_capability` | `controls.go:submitControls`, `settleControlRefusal` | — | — |
| `layered-agent-protocol#staged-skill-discovery-and-selection/8` | Degraded skill selection without opt-in MUST be refused with `capability_degraded` naming `run.skill_selection`. | Design L129–133, proposed | `degraded_without_optin` | `controls.go:submitControls`, `settleControlRefusal` | — | — |
| `layered-agent-protocol#staged-skill-discovery-and-selection/9` | A steer carrying skill selection MUST be refused before admission. | Design L72–73, proposed | `unsatisfiable_control` | `controls.go:submitControls`, `settleControlRefusal` | — | — |
| `layered-agent-protocol#staged-skill-discovery-and-selection/10` | A satisfiable skill choice MUST NOT be refused as unsatisfiable, even if a denied name matches no skill. | Design L102–108, proposed | `unsatisfiable_control` | `controls.go:unsatisfiable`, `settleControlRefusal` | — | — |
| `layered-agent-protocol#staged-skill-discovery-and-selection/11` | A skill choice MUST carry only a `disallowed` array, on a submit or an open message. | Design L57–59, proposed | `schema_invalid` | `schema.go` | schema | schema |
| `layered-agent-protocol#staged-skill-discovery-and-selection/12` | An advertised run skill selection MUST disclose run scope. | Design L83–88, proposed | `undisclosed_selection_scope` | `controls.go:checkSelectionModes` | — | — |
