# Rust hub stdio: a session event too large for the frame

Use the shared toolchain setup in `SKILL.md`, then run:

```sh
(cd rust && cargo test -p oxap-serve --test stdio_session_events)
```

Both tests serve the Rust hub over multi-session stdio with a 2048-byte frame
limit and push a 4 KiB `session.task.started` through the session's
`publish_session_events` sink while an `events` subscription is open. Require
both to pass: before any run event, the subscription ends with
`oxap-stream-failed` and no `run_id`; after a run's events, it ends with
`oxap-frame-limit` naming that run and its last delivered sequence. Both carry
the message `session event too large; read state, then resume the run if
present`, as Go's stdio sends.
