# Rust agent run

`oxap_agent::Run` runs one turn of the native Rust agent loop, ported from
`go/internal/agent/run.go`: it announces the prompts, streams one reply from a
`Streamer`, and ends with exactly one `agent_end` or `run_failed`. A `Cancel`
plays the part of Go's context: each run takes a child of the caller's handle,
so cancelling the caller cancels the run, and a finished run leaves the
caller's handle usable for the next one.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-agent --test run)
(cd rust && cargo clippy -p oxap-agent --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `run` test must pass and show, against a scripted streamer, that a text
run emits `message_start message_end agent_start turn_start text_delta
turn_end agent_end`; that a provider refusal ends with `agent_end` and an
`error` stop reason rather than `run_failed`; that a stream closing without a
terminal fails the run; that a cancel mid-turn or before the first turn
settles `cancelled` without asking the model; and that a cancelled run whose
event buffer is full and unread still finishes, because the last slot is kept
for the terminal.

To see that last check bite, change `EVENT_BUFFER - 1` to `EVENT_BUFFER` in
`rust/agent/src/run.rs`: `a_cancelled_run_settles_onto_a_full_buffer_nobody_is_reading`
must fail. Restore the file afterwards. After a build on another host, touch
the source before rerunning, or Cargo may reuse the mutated build.

Tool calls, the turn limit, retries and stream timeouts are not in this slice
and stay unverified until their own journeys land.
