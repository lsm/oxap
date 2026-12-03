# Go memory skills

Run the public memory adapter consumer and the shared validator fixtures from
the repository root:

```sh
go run .claude/skills/verify/scripts/go-memory-skills.go
go run ./go/cmd/goap check
```

The consumer checks both scripted skills in three catalogs. The enabled skill
is disabled for the run submitted from the open message and enabled again after
cancellation. The other skill stays disabled. A steer carrying the selection
returns `run.skill_selection unsatisfiable`. Require both commands to exit 0
and the consumer to report three catalogs and one refusal. The fixture check
includes the unsupported, degraded and unsatisfiable refusals. The consumer
uses the public Go adapter because the hub skills routes land separately.


The public Go adapter advertises both skill capabilities. Until the hub skills
routes ship, the endpoint and hubs omit both from their wire descriptors.
`TestEndpointRefusesStagedSkills` validates the wire exchange, including the
`unsupported_feature` refusals for a skill listing and a submit with a choice.
