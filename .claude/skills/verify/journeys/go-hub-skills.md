# Go hub skills

Run from the repository root using the isolated Verify setup. The Linux hub
differential job runs the same consumers.

```sh
go build -o "$EVIDENCE/go-client-skills" .claude/skills/verify/scripts/go-client-skills.go
python3 .claude/skills/verify/scripts/hub-skills.py "$EVIDENCE/go-hub" --go-client "$EVIDENCE/go-client-skills"
```

Require exit 0 and five catalogs and three refusals on each hub transport.
The catalog carries the advertised revision. Submit and an opening message
can disable the scripted skill for the started run. It becomes enabled
again after cancellation. The inactive skill stays disabled. Steer rejects
a choice and listing skills in a missing session returns `unknown_session`.
Raw stdio accepts its own revision and refuses the hub revision.

The Go client consumer reads three `Session.Skills` catalogs from the running
HTTP hub and requires the same before, during, and after states. The Linux
hub differential CI job runs the journey.
