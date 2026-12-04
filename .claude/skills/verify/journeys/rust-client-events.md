# Rust client event stream

Use the shared toolchain setup from `SKILL.md`, then run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-client --test events
python3 .claude/skills/verify/scripts/rust-client-events.py --output-dir /tmp/oxap-client-events-<unique>
```

The tests drive `Session::events` on the Rust Hub in process and against a stub
server serving canned SSE. They cover a stream opened before submit yielding the
whole run and ending at its terminal, session events passed through, unknown
frames skipped, an unsequenced `endpoint.shutdown.started` delivered between
two sequences without moving the cursor (the Go and TypeScript clients pin
the same in `go/client/shutdown_test.go` and `clients/ts/test/events.test.ts`),
a run joined mid sequence, a repeated and a skipped sequence, a
frame whose id or session disagrees with its envelope, a body
that is not an envelope, a payload naming another session, run or tool call
than its envelope, the hub's `oxap-overflow` and `oxap-replay-gap` signals and
a signal whose payload does not decode, and a stream refused or served with
another content type. They also cover resume: a dropped stream reconnecting
with `?after=` and `Last-Event-ID` at its last sequence, a strict client
(`with_strict_resume`) ending a drop with `StreamError::Disconnect`, three
reconnects without an event ending the stream, the speculative cursor 0 falling
back when the hub answers `no_run_to_resume`, `events_after` replaying a suffix,
and a resume that continues another run (`ResumeMismatch`) or skips past the
cursor (`SequenceGap`). A caller-built HTTP client (`with_http_client`) with a short
overall timeout must not cut an idle stream, as Go's events client has none.
That test opens one session through an unbounded client first: a hub's first
open compiles the envelope schema, and on a loaded runner that alone outlasted
the short timeout and failed the test at `open`.

The script builds `oxap-rust-hub`, the `events` example and `goxap`, starts each
hub with a memory adapter, and runs the example with and without `validate`.
Require exit 0 and the PASS line. Each run opens a session, opens its event
stream, submits one message, cancels the run, and prints every envelope until
the stream ends. The run's events must start at `run.started` sequence 1, run
contiguously to `run.cancelled`, and nothing may follow it. The example then
calls `events_after(run, 1)`, whose `after` lines must be the same run's events
from sequence 2 to the terminal. `rust.json` and `go.json` must be equal, as
must the two `-validated` files.

Steer holding is in `rust-client-steer.md`.
