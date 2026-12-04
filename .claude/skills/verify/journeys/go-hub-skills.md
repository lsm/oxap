# Go hub skills

Build the Go hub using the command in the
[hub differential job](../../../../.github/workflows/ci-zig.yml), placing the
binary at `$EVIDENCE/go-hub`. Run from the repository root under the isolated
Verify setup.

```sh
go build -o "$EVIDENCE/go-client-skills" .claude/skills/verify/scripts/go-client-skills.go
python3 .claude/skills/verify/scripts/hub-skills.py "$EVIDENCE/go-hub" --go-client "$EVIDENCE/go-client-skills"
```

Require exit 0 and five catalogs and three refusals on each hub transport.
Capabilities carry OXAP request and response IDs. HTTP refusals carry OXAP error IDs.
The catalog carries the advertised revision. Submit and an opening message
can disable the scripted skill for the started run. It becomes enabled
again after cancellation. The inactive skill stays disabled. Steer rejects
a choice and listing skills in a missing session returns `unknown_session`.
Raw stdio accepts its own revision and refuses the hub revision.

The Go client consumer reads three `Session.Skills` catalogs from the running
HTTP hub and requires the same before, during, and after states. The Linux
hub differential CI job runs the journey.
