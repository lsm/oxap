# Go Codex turn settlement

Run from the repository root with the shared Verify setup and an empty temporary
home. Build the Go CLI, then run it against a scripted Codex app server.

```sh
go build -o "$EVIDENCE/goxap" ./go/cmd/goxap
python3 .claude/skills/verify/scripts/go-codex-turn-settlement.py \
  "$EVIDENCE/goxap" "$EVIDENCE/go-codex-turn-settlement"
```

The raw stdio trace must cancel pending input, fail two open actions in start
order, end the open automatic compaction as failed and emit exactly one `run.failed` with `structured_output_failed` and
the native token usage. The endpoint and Go validator must exit 0. The
script retains the trace, endpoint stderr and validator output. The app-server
fixture never launches a real command or calls a provider.
