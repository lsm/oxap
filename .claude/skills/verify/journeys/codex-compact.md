# Manual Codex compaction

Build the Zig or Rust hub using the shared Verify setup. Use the pinned Codex CLI
and a fresh evidence directory. For the Rust hub append `--hub rust`.

```sh
python3 .claude/skills/verify/scripts/codex-compact.py \
  "$OXAP_BIN" "$(command -v codex)" "$EVIDENCE/codex-compact"
```

The probe sends the request behind `/compact` through the stdio hub after
one ordinary turn. It uses an empty home and a loopback Responses model on
a free port. Expect one native `turn/start`, one `thread/compact/start`, a
matching pair of `contextCompaction` items and two model requests. The
requested compaction events must bracket a completed outcome before the run
stops with `compacted`. A busy thread returns `run_active` with or without
`continue: true`. An idle thread refuses continuation as `unsupported_feature`
and focus without consent as `capability_degraded`. Expect hub and probe exit 0.

The compact response must omit `model_id`, `message_ids` and `target_sequence`.
During the held compaction, session state must report the admitted run as
active with status `running`. Zig refuses guidance as `invalid_steer_target` with
`no_model_turn`. Rust refuses unadvertised steering as `unsupported_feature`. No native `turn/steer` may reach Codex.
