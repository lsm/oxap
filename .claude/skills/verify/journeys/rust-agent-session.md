# Rust agent session

`oxap_adapter_oxap::Adapter` opens sessions over the native Rust agent loop and
runs one submit at a time, the Rust counterpart of `zig/src/adapter/oxap`. No
endpoint serves it yet, so this journey drives it through the adapter contract.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-adapter-oxap --test session)
```

The `session` test opens each session through the contract and puts every run's
trace through the shared validator. It must show that two submits are answered
by a loopback HTTP provider, with no real credential, and that the second
request carries the first reply; that a tool call runs in the host and its
result reaches the model; that a running session reports its run, refuses a
second submit and a close, and ends that run with `run.failed` when dropped;
that a failed run leaves the session open with the work it did; that a panic in
the loop fails the run and one in a tool fails only its call; and that an open
or a submit asking for a feature the descriptor does not offer is refused.

To see these bite, in `rust/adapter/oxap/src/session.rs` delete
`state.history = std::mem::take(&mut history);`: the two-turn and failed-run
tests must fail. Change `events.project(uncancelled(event))` to
`events.project(event)`: the drop test must fail. Remove `.chain(stopped)`: the
loop panic test must time out. Restore the file afterwards.
