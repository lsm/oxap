# Rust OpenCode HTTP client

Follow shared setup and the verification mutex in SKILL.md. Run from the
repository root.

```sh
(cd rust && cargo test -p oxap-adapter-opencode --test client)
```

Require exit 0. Each test serves canned HTTP/1.1 answers from a loopback
socket and checks the raw request the client wrote: method, escaped path,
`Authorization`, `Content-Type`, and a JSON body written as Go writes it,
with `<`, `>` and `&` escaped and members in Go's order. Answers cover a
`Content-Length` body, a chunked body, a 409 read as a typed conflict, a
foreign session or receipt, an unknown member, a repeated key, a body over
the frame limit, and a chunk that declares more than the limit and never ends,
which must be refused without waiting for it. An endpoint path is cleaned and
its query kept as Go's `JoinPath` does, and `,` and `;` in a path segment are
escaped as Go's `PathEscape` does.

To see it bite, write the body with `serde_json::to_string` alone: the create
test must fail on the escapes. Skip the chunk-size lines: the session test
must fail. Read a whole chunk before checking the limit: the endless-chunk
test must hang. No live OpenCode server is exercised here.

The client journey also reads two successive frames from a credential-free
loopback event server that keeps the HTTP response open. One frame spans
chunks and the two frames together exceed the per-frame limit. Check that both
arrive, that the request names `/api/event` and accepts SSE, and that an HTTP
refusal keeps its native status and tag with a frame limit below the error
body size. Use `--test client event_stream` to isolate these checks.

For the Zig and Go reference on Linux, run the harness delivery journey with
`--case opencode`. Both hubs must open the event stream and deliver a completed
turn through the scripted peer.

Use `--test client subscription` to check session-scoped delivery. The native
peer sends a session event before readiness and mixes in foreign and global
events. After `server.connected`, require the requested session's durable
event and text delta in order. Check that a repeated durable sequence and an
unknown event for the requested session fail the stream, and that EOF before
readiness fails the subscription. A peer that withholds the HTTP headers
also fails as a readiness error. After readiness, close the subscription
from another thread and verify that an idle read returns `Closed`.

Use `--test client prompt` to check the native prompt wire. Idle auto sends
`steer`, busy auto and explicit queue send `queue`. Check that a receipt for
a different message or session is refused, even with HTTP success.
A malformed adapter-generated ID must report a harness error for a valid
submission.
Require unsupported-input errors for non-user roles and structured content,
and invalid-submission errors for an empty session ID or wrong message count.

Use `--test native_events run_observations` to check inbox identity and
execution outcomes against the pinned corpus. Require unknown event categories
to leave the run observation empty and malformed settlement payloads to fail.

Build the `observe_prompt` example and run it against the same credential-free
loopback peer as the harness delivery journey. From the repository root:

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-adapter-opencode --example observe_prompt
python3 -B - <<'PY'
import runpy
import subprocess
import sys

script = ".claude/skills/verify/scripts/harness-delivery.py"
sys.path.insert(0, script.rsplit("/", 1)[0])
fixture = runpy.run_path(script)
with fixture["fake_http"]() as endpoint:
    subprocess.run(["rust/target/debug/examples/observe_prompt", endpoint], check=True, timeout=10)
PY
```

Require exit 0 with one `run.started` event at sequence 1 for the matching
inbox delivery and one `run.completed` event at sequence 2 with the final
fixture text. The consumer supplies the output captured from the fixture
stream to the reducer. Use `--test run_events` to check that unsolicited
withdrawal and interruption fail once and that unrelated inbox deliveries
produce no run event.
