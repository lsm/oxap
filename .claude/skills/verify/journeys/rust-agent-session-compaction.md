# Rust agent session automatic compaction and its policy

A native Rust agent session takes a compaction policy at open and between runs,
and its loop compacts between turns once the history reaches the policy's
threshold, as Zig's `oxap` adapter does. It needs no credential and no network
beyond loopback.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-adapter-oxap --test session compaction::)
(cd rust && cargo test -p oxap-serve --test service_config token_threshold)
```

Require seven passing adapter tests and one served test. They must show that:

- the probe advertises `run.compaction` as native and
  `session.compaction.policy` as native with the modes `session_open` and
  `session_live`;
- `session.settings.update` with `{"kind":"tokens","tokens":1}` answers with it
  and no previous policy, and the state reports it; the next run that calls a
  tool reports `run.compaction.started` with reason `threshold` after the
  call's end, then `run.compaction.ended` with the same `compaction_id`,
  outcome `completed` and the summary text as an assistant message, and the
  trace validates; the next run's first model message is the installed
  summary;
- every model request of a compacting run, the summary request included,
  carries the run's API key and session id;
- a summary request the provider refuses ends the compaction `failed` with
  error code `compaction_failed`, and the run still completes;
- `auto` on a 100000-token window does not compact a short run and compacts one
  whose history passes the threshold;
- `share` 50 on a 100000-token model opened with a 150000-token window, which
  that model cannot take, compacts a run whose history is about 60000 tokens,
  because the threshold is measured on the window the run is sent;
- an open with `off` reports it in the state; `tokens` without a count, `share`
  of 0 or 101, `auto` or `share` on a model with no window, and an unknown kind
  are refused naming `session.compaction.policy`;
- the served binary opened with a token threshold of 1 answers the open with the
  policy and streams `run.compaction.started` and `run.compaction.ended`
  (`completed`, summary `done`) before `run.completed`.

To see these bite, delete the `if let Some(policy)` block in `prepare` in
`rust/adapter/oxap/src/session.rs`: the threshold, failure, auto and served
tests must fail. Restore the file afterwards.
