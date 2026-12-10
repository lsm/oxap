# Rust client steer holding

Use the shared toolchain setup from `SKILL.md`, then run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-client --test steer
python3 .claude/skills/verify/scripts/rust-client-steer.py --output-dir /tmp/oxap-client-steer-<unique>
```

The tests drive a stub server that sends `run.steer.applied` on an open event
stream while the steer's submit is still waiting for its admission. The stream
must not yield the settlement until `submit` has returned. A settlement naming a
request this session is not submitting is delivered in order.

The script builds `oxap-rust-hub`, the `steer` example and `goxap`, and starts
each hub with a memory adapter. The example opens a session and its event
stream, submits one message, steers the running run, cancels it, and prints
every envelope until the stream ends. Require exit 0 and the PASS line: the
steer is admitted `steered`, exactly one settlement names its submission, the
stream ends at `run.cancelled` with contiguous sequences, and `rust.json`
equals `go.json`.

The live hubs settle a steer after its admission anyway, so the ordering itself
is pinned only by the stub test.
