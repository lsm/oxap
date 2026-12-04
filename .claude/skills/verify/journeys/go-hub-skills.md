# Go hub skills

Run from the repository root using the isolated Verify setup. The Linux hub
differential job runs the same consumers.

```sh
go build -o "$EVIDENCE/goap" ./go/cmd/goap
python3 .claude/skills/verify/scripts/hub-skills.py "$EVIDENCE/goap" --go
```

Require exit 0 and five catalogs and three refusals on each hub transport.
The catalog carries the advertised revision. Submit and an opening message
can disable the scripted skill for the started run. It becomes enabled
again after cancellation. The inactive skill stays disabled. Steer rejects
a choice and listing skills in a missing session returns `unknown_session`.
Raw stdio accepts its own revision and refuses the hub revision.
