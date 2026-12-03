# OpenCode step retry delay

Follow the shared Verify setup. Build both endpoints from the tree under
verification and run from the repository root.

```sh
zig build --build-file zig/build.zig install -Doptimize=ReleaseSafe --prefix "$EVIDENCE/oxap"
go build -o "$EVIDENCE/goap" ./go/cmd/goap
python3 .claude/skills/verify/scripts/opencode-step-retry-after.py "$EVIDENCE/oxap/bin/oxap"
python3 .claude/skills/verify/scripts/opencode-step-retry-after.py "$EVIDENCE/goap" --verb hub
```

The credential-free loopback server emits the OpenCode step-failure fixture on
the native HTTP event stream. Both stdio hubs must exit 0 and publish one
`run.failed` with the provider's error and `retry_after_ms=1500`. Before the fix,
the hubs report `opencode_invalid_step_event` instead. The same probe requires
zero to survive, an omitted delay to stay absent, and negative, fractional and
string delays to produce `opencode_invalid_step_event`.
