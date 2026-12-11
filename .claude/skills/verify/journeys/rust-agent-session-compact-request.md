# Rust agent session compaction on request

A native Rust agent session takes `session.compact` and runs the compaction as
a run of its own, as Zig's `oxap` adapter does. It needs no credential and no
network beyond loopback.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-adapter-oxap --test session compact::)
(cd rust && cargo test -p oxap-serve --test service_config compacts_on_request)
```

Require eight passing adapter tests and one served test. They must show that:

- the probe advertises `session.compact` as native;
- a compaction after one run is admitted `started` on an idle session and
  streams exactly `run.started`, `run.compaction.started` (reason
  `requested`), `run.compaction.ended` (`completed`, the summary text) and
  `run.completed` with stop reason `compacted` and the summary as its final
  response; the focus ends the summary request, the trace validates, and the
  next run's model request is the installed summary, its acknowledgement and
  the new prompt; the state then lists only the submit, not the compact
  request, in `as_of.admitted_submit_requests`, and a running compaction's
  `active_runs` entry names no admitted submit request;
- an idle session with no history, and one already compacted, refuse it as an
  invalid submission; `steer` delivery is refused naming
  `session.message.delivery.steer` and `continue` naming `session.compact`;
- a summary request the provider refuses ends the compaction `failed` and the
  run `run.failed` with a retriable `compaction_failed`, and the next run still
  sees the original history;
- a summary the provider aborts, with no cancel and the session still open,
  ends the run `run.failed` with `compaction_failed` and the message `the
  provider aborted the summary`, not the dropped-session one;
- a steer into a running compaction, or one naming a queued compaction, is
  refused `no_model_turn` (Decision 0044), and a cancel ends it with
  `run.compaction.ended` `cancelled` then `run.cancelled`;
- a compaction cancelled the moment it is admitted still opens with
  `run.started` then `run.compaction.started`, and its trace validates;
- dropping the session while a compaction runs ends it `failed` and the run
  `run.failed` with the dropped-session message, never `run.cancelled`;
- the served binary answers a `session.compact.request` on the `submit` op and
  streams `run.compaction.started` (reason `requested`) and `run.completed`
  with stop reason `compacted` and final response `done`.

To see these bite, make `compactor` in `rust/adapter/oxap/src/session.rs`
return `None`: every test above must fail. Restore the file afterwards.
