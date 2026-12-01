# Rust client session calls

Use the shared toolchain setup from `SKILL.md`, then run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-client --test session
python3 .claude/skills/verify/scripts/rust-client-session.py --output-dir /tmp/oap-client-session-<unique>
```

The tests drive `Session::submit`, `cancel`, `state` and `close` on the Rust
Hub in process and against a stub server that sees every request. They cover
the route and envelope each call sends, a request naming another session
refused before anything is sent, a reply whose payload names another session or
run than its envelope, and a close answered with anything but 204.

The script builds `oap-rust-hub`, the `session` example and `goap`, starts each
hub with a memory adapter, and runs the example with and without `validate`.
Require exit 0 and the PASS line. Each run submits one message (accepted,
`started`, with a run id), reads state, has an unknown run's cancel refused,
cancels the real run, closes a second idle session, and has state and a second
close on it refused. `rust.json` and `go.json` must be equal, as must the two
`-validated` files.
