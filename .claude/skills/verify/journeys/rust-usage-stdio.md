# Read provider usage over Rust stdio

From the repository root, build the hub and replay six frames with an empty
child environment. Leave the build directory outside the checkout.

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-serve --bin oxap-rust-hub
target=$(python3 .claude/skills/verify/scripts/rust_workspace.py)
python3 .claude/skills/verify/scripts/rust-usage-stdio.py "$target/debug/oxap-rust-hub"
cargo test --locked --manifest-path rust/Cargo.toml -p oxap-serve --test provider_stored usage_replays
```

Expect `exit=0 replies=6` and a PASS. OpenCode Go reports unavailable without
a key. The unfiltered reply has unique provider IDs. Unknown providers, missing
grants, malformed filters and Agent frames each return the expected error.

The loopback replay serves one recorded OpenCode Go response. The unfiltered
and filtered requests must both return 30%, 100% and 50% from that one read.
The live grant must return only its own remaining request count of two.
