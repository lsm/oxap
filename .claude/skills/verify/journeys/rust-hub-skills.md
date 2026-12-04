# Rust hub skills

From the repository root, hold the shared Verify lock and run:

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-serve --bin oap-rust-hub
npm --prefix clients/ts run build
python3 .claude/skills/verify/scripts/hub-skills.py rust/target/debug/oap-rust-hub --rust
```

Require five catalogs, three refusals, and exit 0 on each of wrapped stdio and
HTTP. A skill choice in a submit or opening message disables the scripted skill
for that run. Cancellation restores it. The inactive skill stays disabled.
Steer rejects a choice, and listing an unknown session returns `unknown_session`.
The catalog carries the hub revision. Raw stdio accepts its own revision and
refuses the hub revision.

The TypeScript consumer reads three catalogs through `session.skills()` on
the running Rust HTTP hub. It requires the same initial, disabled, and restored
states. The Linux backend parity job runs the journey.
