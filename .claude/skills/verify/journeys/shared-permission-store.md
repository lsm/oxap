# Zig and Rust sessions sharing remembered permissions

Build the ReleaseSafe binary using the shared setup in `SKILL.md`, then run:

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-tools --example permission_save
python3 .claude/skills/verify/scripts/shared-permission-store.py zig/zig-out/bin/oxap rust/target/debug/examples/permission_save
```

Two `oxap serve` processes in ask mode and two Rust processes share one
`permissions.json` under a temporary `HOME`. The script first holds
`permissions.json.lock` itself and answers one Zig call with `approve_always`;
that call must wait until the lock is released. Then all four processes save
answers at the same time, the Rust ones for as long as the Zig ones are saving.

Require PASS: the Zig save waited, no process failed to save, and the file holds
every answer given plus the one it started with. The Rust SDK CI job runs this.
