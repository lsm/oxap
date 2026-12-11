# Rust agent session reasoning level, context window and output limit

A native Rust agent session takes its reasoning level, context window and output
limit at open, and all three between runs. This journey drives the
adapter through its contract with a scripted loop that records the reasoning
effort, the model's window and the output limit each turn was sent with;
`rust-served-native-session.md` covers the same settings through the served
binary. It needs no credential and no network.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-adapter-oxap --test session settings::)
```

Require fifteen passing tests. They must show that:

- the probe advertises `session.reasoning` as native with the modes
  `session_open` and `session_live`;
- a plain open reasons `low`, on the model's window, with an output limit of
  32768, and its state reports `low`;
- `thinking_level`, `context_window` and `output` in the open's `oxap` metadata
  reach the turn; `output` `max` and a count above the model's limit both send
  the model's limit; metadata `minimal` runs as `low`; the open's
  `reasoning_level` wins over the metadata's;
- malformed metadata is ignored and leaves the defaults;
- under `auto`, a reply cut off at the limit is retried with the model's own
  limit, as in Zig; under a token count it is not;
- a `context_window` of 10000 sends an output limit between 8000 and 8976, the
  room the prompt leaves, one of 1000 sends 1024, and one of 1000000 leaves
  32768, as Zig's `outputLimit` does;
- an open whose `reasoning_level` is `minimal`, `ultra` or unknown is refused
  naming `session.reasoning` and the field `reasoning_level`;
- `session.settings.update` answers with the new level and the previous one, the
  state and the next turn follow it;
- an update to `minimal` or `ultra`, one carrying a compaction policy it cannot
  measure, one with no level and no policy, and one naming another session are
  refused and leave the level as it
  was; a closed session refuses it with `SessionClosed`, and a live run with
  `RunActive` until it ends;
- an update whose `oxap` extensions carry `context_window` and `output` sends
  them on the next turn, and a `null` window sends the model's own again;
- an update carrying a window or output limit that is zero, negative, not a
  count, or above the model's ceiling or limit is refused with
  `InvalidSubmissionDetail` and leaves the level, window and limit as they were;
- a window above a newly chosen model's ceiling is put aside, so its turns send
  that model's own window, even after an update that names no window, and
  switching back to a model that takes it sends it again, as in Zig; an open
  window above the opening model's ceiling waits the same way; a `null` window
  set meanwhile replaces the one put aside;
- the ceiling is the larger of the model's window and the provider catalog's
  `max_context_window`, so an open window of 1000000 on an `openai-codex` model
  whose own window is 400000 is sent as asked, a live update to 800000 is sent
  too, and one to 1000001 is refused.

To see the put-aside bite, make `apply` in `rust/adapter/oxap/src/settings.rs`
pass the model's own window as the ceiling, or make `live` refuse above the
model's own window: the catalog test must fail. Restore
the file afterwards.

To see these bite, delete `state.settings.apply(&mut config);` in `prepare` in
`rust/adapter/oxap/src/session.rs`: the default, metadata and live-update tests
must fail, and so must the served test in `rust-served-native-session.md`.
Restore the file afterwards.
