# Rust client SSE reader

Use the shared toolchain setup from `SKILL.md`, then run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-client
python3 .claude/skills/verify/scripts/rust-client-sse.py --output-dir /tmp/oxap-client-sse-<unique>
```

The unit tests port `go/client/sse_test.go`: line terminators, a leading BOM,
comments, field rules, NUL ids, data-less blocks, an unterminated tail, and a
reader that hands back the unread rest after one frame.

The script builds `oxap-rust-hub` and the `sse_frames` example, opens a memory
session on the real HTTP Hub, pipes `GET /sessions/{id}/events` through `curl
-N` into the example while it is live, and submits one run. It stops at the
permission gate. Require exit 0, the PASS line, and four frames
(`run.started`, `content.delta`, `action.call.requested`,
`action.permission.requested`) with ids `run-1:1` to `run-1:4`. `frames.json`
holds the example's frames beside an independent Python parse of the same
bytes in `events.sse`; they must be equal.
