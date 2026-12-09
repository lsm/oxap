# Rust stdio submit and compaction

Use the shared setup and hold the Verify lock. Build and drive the Rust hub
through the wrapped stdio protocol from the repository root.

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-serve --bin oxap-rust-hub
python3 .claude/skills/verify/scripts/rust-stdio-submit.py rust/target/debug/oxap-rust-hub
```

Require seven correlated replies and process exit 0. A memory session admits a
message, steers the same run, and accepts cancellation. Compaction refuses steer
and admits a new run through the same submit operation. The reply envelope and
payload agree on the run and session, and the envelope names the original request.
The helper uses an isolated home and no provider credentials.

The `oxap-serve` integration suite's `stdio_submit` target drives the wrapped
stdio server with a smaller frame limit. It checks the exact refusal and visible
session state after cancellation, a steer left live, a run already settled at
cancel time, and a cancellation that is acknowledged without settlement. The
default-limit CLI journey exercises ordinary framing and both admission forms.
