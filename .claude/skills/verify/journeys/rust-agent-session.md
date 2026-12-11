# Rust agent session

`oxap_adapter_oxap::Adapter` opens sessions over the native Rust agent loop and
runs their submits in order, the Rust counterpart of `zig/src/adapter/oxap`.
This journey drives it through the adapter contract;
`rust-served-native-session.md` drives it through the Rust server.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-adapter-oxap --test session)
```

The `session` test opens each session through the contract and puts every run's
trace through the shared validator. It must show that two submits are answered
by a loopback HTTP provider, with no real credential, and that the second
request carries the first reply; that a tool call runs in the host and its
result reaches the model; that a busy session queues eight runs, refuses a
ninth, and runs the eight in order with each reply in the next request; that a
replay repeats the events after a cursor, follows a run still going, and refuses
a cursor older than the kept events; that the model is told the workspace root;
that a running session refuses a close and ends both its running and its queued
run with `run.failed` when dropped; that a failed run leaves the session open
with the work it did; that a panic in the loop fails the run and one in a tool
fails only its call; that cancelling a running run closes its open call, signals
the tool and ends it with `run.cancelled` while the session stays usable; that
cancelling a queued run ends only that run; that cancelling a run whose `Shell`
command is running, with `oxap_tools::tool::execute_cancellable` as the session's
tool runner, ends the command and the child it started; that a `cd` in one `Shell`
call is reported as a `cwd:` line and is where the next call naming the default
workspace root starts, even when the call's output spills; that a call the session's permission
policy refuses fails without running and the model is told; that an open picks
its own permission mode and workspace; that remembered decisions are followed;
that a call the policy asks about waits for the declared responder, refuses any
other answer and runs once approved; that a one-time answer is asked again while an
always answer also settles later sessions, except that it lasts only the session
when the store could not be read, whose file stays as it was; that cancelling a run
or dropping the session closes its open request; that a call reaching the policy
after a cancel asks nothing; that a model's `request_user_input` call waits for
the declared responder, refuses an answer that misses a required question,
picks an option not offered or answers twice, and returns the accepted answers
to the model, while malformed questions fail the call without asking, a cancel
resolves the question `cancelled`, and an open setting `user_input` to `false`
is not offered the tool; and that an open or a submit asking for a feature the descriptor does not offer is
refused.

To see these bite, in `rust/adapter/oxap/src/session.rs` delete `state.history =
history;`: the two-turn, queue and failed-run tests must fail. In `settle`,
replace `self.promote(&mut state)` with `None`: the queue and drop tests must
time out. Change `uncancelled(*event)` there to `*event`: the drop test must fail.
In `drive`, change `LOOP_STOPPED.into()` to `String::new()`: the loop panic test
must fail. In `stop`, delete `run.cancel.cancel();`: the two tests that cancel a
running run must fail. In `Run::stop`, delete `self.answer = None;`: the tests that
cancel or drop an asking run must time out. In `request`, delete the `is_cancelled`
check: the ask-after-cancel test must fail. In `close_open` in `projection.rs`,
delete the `permission_resolved` line: the tests that cancel or drop an asking run
must fail. In `promote`, delete the `Run::executing` check: the
overlap test must fail. In `permission.rs` beside it, replace
`Arc::new(SessionGate { host, session })` with `Arc::new(session)`: the host gate
test must fail. Restore the file afterwards. In `rust/agent-tools/src/tool.rs`, make
`execute_cancellable` pass `&|| false` instead of `cancelled`: the Shell cancel
test must fail. In `rust/adapter/oxap/src/cwd.rs`, delete
`*current = under;`: the `cd` test must fail. Restore both files.
