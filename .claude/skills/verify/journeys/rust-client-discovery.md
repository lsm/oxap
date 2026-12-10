# Rust client discovery

Use the shared toolchain setup from `SKILL.md`, then run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-client --test client
python3 .claude/skills/verify/scripts/rust-client-discovery.py --output-dir /tmp/oxap-client-discovery-<unique>
```

The tests start the Rust Hub in process and a one-reply stub server. They cover
the adapter listing, a capabilities read, a typed `unknown_adapter` refusal, a
plain-text failure with no code, a failure body cut to 300 characters, a
response of the wrong envelope type, and an adapter name escaped as one path
segment.

The script builds `oxap-rust-hub`, the `discover` example and `goxap`, starts each
hub with a memory adapter, and runs the example against it. Require exit 0, the
PASS line, and matching revisions on the adapter and capabilities lines for
each hub. Expect `reference-memory-v17` for Rust and `reference-memory-v19` for
Go during the staged skills rollout. Both hubs report endpoint `reference.memory`
and `refused 404 unknown_adapter`. `rust.json` and `go.json` hold the example's
lines beside a reference built from plain HTTP reads; they must be equal.
