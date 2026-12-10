# Rust agent run events

`oxap_adapter_oxap::RunEvents` turns the events of one native Rust agent run
into OXAP run events, the Rust counterpart of `translate` and `settle` in
`zig/src/adapter/oxap/adapter.zig`. `rust-agent-session.md` covers the sessions
that publish them.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-adapter-oxap)
(cd rust && cargo test -p oxap-agent --test run --test provider_streamer)
```

The `run_events` test drives whole loop runs from a scripted provider and puts
every resulting trace through the shared validator. It must show that a reply's
deltas share one message that `content.completed` closes with that reply's
tokens; that a tool call's events follow its reply; that pretty-printed
arguments stay on one line; that invalid arguments, such as a string holding a
raw newline or a repeated key, are reported as their exact text; that an image
result is carried as parts; that a failed tool keeps its text and details; that
a call whose start the loop never reported, as with an MCP call, has no events
however it ends; that a call whose end was dropped is cancelled before the run
ends; that a refusal or an unfinished stream fails the run with its reason; that
the terminal sums every reply's tokens; and that a cancel mid-reply or mid-call
settles `run.cancelled`.

To see these bite, delete `self.emit(Event::ReplyEnd(usage));` in
`rust/agent/src/run.rs`: the four tests that read tokens must fail. Delete
`.replace(['\n', '\r'], " ")` in `rust/adapter/oxap/src/projection.rs`: the
tool call test must fail. Delete `self.open_call = Some(call);` there: every test
that reads a tool call's end must fail. Restore both files afterwards.
