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

Require exit 0 and `Three-way fixture passes: 8/8`. The verifier checks
ACP, Claude, Codex, DeepSeek, DeepSeek model switching, Hermes, memory
and Pi with two open tool calls through the three real stdio endpoints. Each fixture compares the envelopes, sequenced
run order and data written to the scripted harness. The memory adapter
runs in-process.

For Codex, the Zig comparison expects the cataloged steer revision, the
native feature, and an `invalid_steer_target` refusal for idle steering.
Both comparisons still check all shared run events and native messages. Use `-run '^TestBackendsMatchOxap$/^codex$'` with
`go test ./go/cmd/goxap -count=1 -v` to isolate this fixture.

For Pi, use `-run '^TestBackendsMatchOxap$/^pi-two-open-calls$'` to isolate
the fixture. It compares both tools' settlement order, raw request and reply
links, and the native prompt writes. The Rust comparison expects its partial
capability descriptor and revision. The separate Pi cancel fixture still runs
through Go and Zig.

The memory comparison requires `reference-memory-v19` and
`run.tool_selection.constraints.unexcludable: ["scripted_tool"]` on all
three wires. It also requires `skills.list` and `run.skill_selection` to
be absent from the raw endpoints.

All three multi-session hubs advertise both run skill features. Go also
advertises both session selection keys at `reference-memory-v21`; Rust and
Zig report `reference-memory-v20` and omit them. The wrapped stdio and HTTP
checks assert these exact differences before comparing the remaining fields. The hub skills journeys check the same full catalog on both
transports after the hub acknowledges the session open.

The Rust payload fixture test also checks the four exact Go-only session
selection frames while the Rust wire types are pending. Remove this exception
when Rust preserves those fields.
