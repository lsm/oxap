# Rust Claude terminal cleanup

Follow the shared setup and mutex in `SKILL.md`. Run from the repository root
with a physical temporary path on macOS:

```sh
cargo build --locked --manifest-path rust/Cargo.toml --bin oxap-rust-hub
PYTHONDONTWRITEBYTECODE=1 python3 .claude/skills/verify/scripts/rust-claude-terminal-cleanup.py \
  rust/target/debug/oxap-rust-hub
```

Require exit 0 and ten ordered events over the real hub's stdio subscription.
A credential-free native peer opens a tool call, asks for permission and starts
compaction before reporting a completed turn twice. Check that the tool
cancellation, permission resolution and unreported compaction failure precede one
run terminal. The peer requires one native response to the pending permission
and EOF after close. The hub must report an idle session at cursor ten.
