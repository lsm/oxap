# Rust agent session

`oxap_adapter_oxap::Adapter` opens sessions over the native Rust agent loop and
runs their submits in order, the Rust counterpart of `zig/src/adapter/oxap`. No
endpoint serves it yet, so this journey drives it through the adapter contract.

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
fails only its call; and that an open or a submit asking for a feature the
descriptor does not offer is refused.

To see these bite, in `rust/adapter/oxap/src/session.rs` delete `state.history =
std::mem::take(&mut history);`: the two-turn, queue and failed-run tests must
fail. Replace `return self.promote(&mut state);` with `return None;`: the queue
and drop tests must time out. Change `events.project(uncancelled(event))` to
`events.project(event)`: the drop test must fail. Remove `.chain(stopped)`: the
loop panic test must time out. Restore the file afterwards.
