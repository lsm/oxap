# Served backend parity

From the repository root, hold the shared verification lock and build the
endpoints from the same source tree under the verify skill's isolated setup.

```sh
zig build --build-file zig/build.zig install --prefix "$EVIDENCE/zig" -Doptimize=ReleaseSafe
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-serve --bin oxap-rust-hub
OXAP_ZIG_BIN="$EVIDENCE/zig/bin/oxap" \
OXAP_RUST_HUB_BIN="$PWD/rust/target/debug/oxap-rust-hub" \
  bash .claude/skills/verify/scripts/backend-parity.sh
```

Require exit 0 and `Three-way fixture passes: 9/9`. The verifier checks
ACP, Claude, Codex, DeepSeek, DeepSeek model switching, Hermes, memory,
OpenCode and Pi with two open tool calls through the three real stdio endpoints. Each fixture compares the envelopes, sequenced
run order and data written to the scripted harness. The memory adapter
runs in-process.

For Codex, the Zig comparison expects the cataloged steer revision, the
native feature, and an `invalid_steer_target` refusal for idle steering.
Both comparisons still check all shared run events and native messages. Use `-run '^TestBackendsMatchOxap$/^codex$'` with
`go test ./go/cmd/goxap -count=1 -v` to isolate this fixture.

For OpenCode, use `-run '^TestBackendsMatchOxap$/^opencode$'` to isolate
the fixture. Expect a started run, its text delta, a completed reply with native
usage and cost, and a return to idle. The loopback transcript must contain the
same session creation, event subscription and prompt body. The Rust comparison
expects its narrower descriptor and state projection. It maps generated IDs
while keeping the native prompt tied to the submit response and all sequenced
events tied to the admitted run.

For Pi, use `-run '^TestBackendsMatchOxap$/^pi-two-open-calls$'` to isolate
the fixture. It compares both tools' settlement order, raw request and reply
links, and the native prompt writes. The Rust comparison expects its partial
capability descriptor and revision. The separate Pi cancel fixture still runs
through Go and Zig.

The memory comparison requires `reference-memory-v19` and
`run.tool_selection.constraints.unexcludable: ["scripted_tool"]` on all
three wires. It also requires `skills.list` and `run.skill_selection` to
be absent from the raw endpoints.

All three multi-session hubs advertise both run skill features and both session
selection features at `reference-memory-v21`. The wrapped stdio comparison
checks the full descriptors. Go and Rust descriptors also compare over HTTP.
