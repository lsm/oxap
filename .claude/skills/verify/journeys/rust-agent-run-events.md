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
a call whose start was never seen has no events however it ends; that a call
whose end was dropped is cancelled before the run ends; that a refusal or an
unfinished stream fails the run with its reason; that the terminal sums every
reply's tokens; and that a cancel mid-reply or mid-call settles `run.cancelled`.
It must also show that a call the loop refuses itself, because the reply was
cut off, the call had no id, or a queued steer skipped it, is reported as
`action.call.failed` with the loop's reason, a call with no id under an id the
endpoint mints, while a call naming no tool stays unreported because the wire
requires a name; that a finished call's `extensions.oxap.tool_usage` carries
its sizes before and after the output middleware, its estimated tokens and its
artifacts; and that the terminal's `extensions.oxap.context_tokens` is the
estimate for the last request, as in Zig. A compaction end whose start was
never seen has no event.

To see these bite, delete `self.emit(Event::ReplyEnd(usage));` in
`rust/agent/src/run.rs`: the four tests that read tokens must fail. Delete
`.replace(['\n', '\r'], " ")` in `rust/adapter/oxap/src/projection.rs`: the
tool call test must fail. Delete `self.open_call = Some(call);` there: every test
that reads a tool call's end must fail. Change `let mut reported = true;` in
`run.rs` to `false`: both refused-call tests must fail. Delete
`self.emit(Event::ContextUsage(context_tokens(&request)));` there: the sizes
test must fail on `context_tokens`. Restore both files afterwards.
