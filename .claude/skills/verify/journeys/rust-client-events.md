# Rust client event stream

Use the shared toolchain setup from `SKILL.md`, then run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-client --test events
python3 .claude/skills/verify/scripts/rust-client-events.py --output-dir /tmp/oap-client-events-<unique>
```

The tests drive `Session::events` on the Rust Hub in process and against a stub
server serving canned SSE. They cover a stream opened before submit yielding the
whole run and ending at its terminal, session events passed through, unknown
frames skipped, a run joined mid sequence, a repeated and a skipped sequence, a
frame whose id or session disagrees with its envelope, a body
that is not an envelope, a payload naming another session, run or tool call
than its envelope, the hub's `oxap-overflow` and `oxap-replay-gap` signals and
a signal whose payload does not decode, a connection lost before the
terminal, and a stream refused or served with another content type.

The script builds `oap-rust-hub`, the `events` example and `goap`, starts each
hub with a memory adapter, and runs the example with and without `validate`.
Require exit 0 and the PASS line. Each run opens a session, opens its event
stream, submits one message, cancels the run, and prints every envelope until
the stream ends. The run's events must start at `run.started` sequence 1, run
contiguously to `run.cancelled`, and nothing may follow it. `rust.json` and
`go.json` must be equal, as must the two `-validated` files.

Reconnection, replay after a cursor and steer holding are not ported yet; a
dropped connection ends the stream with `StreamError::Disconnect`.
