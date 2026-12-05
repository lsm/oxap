# OpenCode step retry delay

Follow the shared Verify setup. Build the endpoints and Rust session example from the tree under
verification and run from the repository root.

```sh
zig build --build-file zig/build.zig install -Doptimize=ReleaseSafe --prefix "$EVIDENCE/oxap"
go build -o "$EVIDENCE/goxap" ./go/cmd/goxap
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-adapter-opencode --example submit_prompt
python3 .claude/skills/verify/scripts/opencode-step-retry-after.py "$EVIDENCE/oxap/bin/oxap"
python3 .claude/skills/verify/scripts/opencode-step-retry-after.py "$EVIDENCE/goxap" --verb hub
python3 .claude/skills/verify/scripts/opencode-step-retry-after.py rust/target/debug/examples/submit_prompt --verb rust
```

The credential-free loopback server emits the OpenCode step-failure fixture on
the native HTTP event stream. Both stdio hubs and the Rust session example must exit 0 and publish one
`run.failed` with the provider's error and `retry_after_ms=1500`. The probe also checks
the original top-level form, precedence when both are present, null fallback,
zero, and omission. Both delay fields reject negative, fractional and string
values, and the decoder still rejects unknown members at either level.
