# Go memory session selection

Follow shared isolation and mutex setup in `SKILL.md`. Build the Go hub
and run the served memory adapter journey:

```sh
go build -o "$EVIDENCE/goxap" ./go/cmd/goxap
python3 .claude/skills/verify/scripts/go-memory-session-selection.py "$EVIDENCE/goxap"
```

Require PASS and exit 0. Open, state and reopen must report the two retained
choices. The skill stays disabled in the session catalog, including after
reopen. An attempt to change the skill choice while reopening must be refused.
Run `goxap check` to confirm the retained-state and catalog fixtures.
