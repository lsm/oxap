# Manual Codex compaction

Build the Zig, Go or Rust hub using the shared Verify setup. Use the pinned Codex CLI
and a fresh evidence directory. For Rust append `--hub rust`. For Go build `go build -o "$EVIDENCE/goxap" ./go/cmd/goxap`, use that binary and append `--hub go`.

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
`no_model_turn`. Go and Rust refuse unadvertised steering as `unsupported_feature`. No native `turn/steer` may reach Codex.

For automatic compaction run
`python3 .claude/skills/verify/scripts/codex-context-usage.py "$EVIDENCE/goxap" --go --automatic`.
Expect four paired compactions across two ordinary turns, with reasons
threshold, overflow, overflow and threshold. Both runs finish with `end_turn`.

For Go, let the caller's deadline expire while waiting for the turn. Then
shut down the hub in two cases, before and after native acknowledgement.
Shutdown must finish within two seconds and return a closed-session error to
the pending caller. All three cases must release the session ID and close
the subscription without another adapter call.

```sh
go run .claude/skills/verify/scripts/go-codex-compact-timeout.go \
  "$(command -v python3)" "$PWD/.claude/skills/verify/scripts/codex-context-usage.py"
```
