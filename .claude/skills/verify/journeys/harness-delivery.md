# Harness turn delivery

Use the shared verification mutex and isolated setup from SKILL.md. Run this
journey on Linux. The built-in oxap adapter loads its model catalog at startup,
which can import from the macOS Keychain.

```sh
zig build --build-file zig/build.zig install -Doptimize=ReleaseSafe --prefix "$EVIDENCE/oxap"
go build -o "$EVIDENCE/goxap" ./go/cmd/goxap
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-serve --bin oxap-rust-hub \
  --target-dir "$EVIDENCE/rust-target"
python3 -B .claude/skills/verify/scripts/harness-delivery.py \
  --oxap "$EVIDENCE/oxap/bin/oxap" --goxap "$EVIDENCE/goxap" \
  --rust-hub "$EVIDENCE/rust-target/debug/oxap-rust-hub" \
  --output-dir "$EVIDENCE/harness-delivery"
```

The subprocesses use disposable state and synthetic peers without provider
credentials. The stdio client subscribes before submitting, then checks the
ordered content, tool lifecycle, terminal status and final reply. The terminal
and reply share the `run.completed` envelope. The native DeepSeek fixture sends
624 indexed reasoning fragments in one batch and repeats the run with the pipe
unread until the peer posts the turn end. It must finish without an overflow or
sequence gap in either case.

The table checks the Zig, Go and Rust registries and runs each case on every
hub that registers its adapter. Adding a registered type requires a case.
Pi runs on all three hubs and delivers eight events, including three tool
events and one completed reply. Add `--case pi` to isolate it.
OpenCode runs on all three hubs against an explicit loopback endpoint. It
checks native session creation, password allowlist precedence, reasoning and
text, three tool lifecycle events, native usage and a completed reply. Add
`--case opencode` to isolate it or repeat `--runtime` to select hubs.
Each harness fixture requires reasoning before the assistant reply. The
in-memory reference backend has no native reasoning and checks text delivery.

Inspect the per-case JSONL and stderr alongside the printed counts and exit
status. CI runs this journey on every pull request and retains both files.
