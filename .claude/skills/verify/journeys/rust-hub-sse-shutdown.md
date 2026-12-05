# Rust hub SSE shutdown announcement

Use shared setup from `SKILL.md`, then run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-serve --test http_events --test http_shutdown
cargo build --manifest-path rust/Cargo.toml -p oxap-serve --bin oxap-rust-hub
python3 .claude/skills/verify/scripts/rust-hub-sse-shutdown.py --hub rust/target/debug/oxap-rust-hub --output-dir /tmp/oxap-hub-sse-shutdown-<unique>
```

The script starts the real `oxap-rust-hub serve --addr=...` with a memory
adapter, opens a session and its `GET /sessions/{id}/events` stream, submits
one message, then posts `/shutdown` with `graceful` and then `force`. Require
exit 0 and the PASS line. The graceful answer must be `draining` and the force
answer `stopping`. The stream must carry one `endpoint.shutdown.started` after
each, with payload `{"mode":"graceful"}` and then `{"mode":"force"}`. Both
envelope IDs must start with `oxap-shutdown-`. Neither frame may have an SSE
`id`, and neither envelope may carry `sequence`,
`session_id` or `run_id`. Every other data frame must be sequenced. The hub
must then exit 0. `frames.txt` in the output directory holds the raw SSE lines.
