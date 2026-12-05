# Rust OpenCode queue ownership

Use the shared verification mutex and isolated setup in SKILL.md. Build the
Rust hub and run it against the scripted OpenCode server:

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-serve --bin oxap-rust-hub
python3 -B .claude/skills/verify/scripts/rust-opencode-queue-ownership.py \
  --hub rust/target/debug/oxap-rust-hub
```

Require exit 0 with one queued admission and no recoverable prompt. With
session history enabled, the run record keeps the admission while the native
server keeps the prompt. Graceful shutdown reports neither a held nor a lost
prompt and continues draining native runs. After restart, a reopen that asks
to withdraw the queued run must be refused because native reopen is
unadvertised. Run the
[Rust hub graceful hold journey](rust-graceful-hold.md) as well to check that
hub-owned prompts still wait for re-delivery.
