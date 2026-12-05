# Adapter corpus layout

Use the shared setup in SKILL.md. From the repository root, run:

```sh
node scripts/check-old-names.mjs --base origin/main
python3 .claude/skills/verify/scripts/adapter-corpus-projection.py
go run ./go/cmd/goxap check
python3 .claude/skills/verify/scripts/copilot-harness-corpus.py --output-dir "$EVIDENCE/copilot-corpus"
```

The name gate must exit 0 with no additions. The projection probe must accept
a mapped entry and a byte-identical capture in new corpus paths, then reject
the expanded capture. The catalog check must exit 0
and end with `PASS check` after checking the pinned corpus revisions.
The Copilot replay must exit 0, produce traces from the renamed expectation
and prefix files, and report acceptance by the Go and Zig validator commands.

Use the Claude, DeepSeek and Hermes corpus replay suites in CI to cover
synthetic control frames. The fixtures use the `oxap-control` action and
`oxap_control` type. The replays must accept those controls and emit the
same expected envelopes.

The Codex outbound replay compares the exact frames recorded by the Go
adapter in `conversation-v2.json`. The version 2 recording uses the current
cancellation wording in all three adapters. The version 1 recording preserves
the original exchange. See [the Codex replay journey](rust-codex-corpus.md) for
the focused checks.
