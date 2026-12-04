# Retired 0.1 requests on the hub and provider transports

Every 0.2 transport refuses an `open-agent-protocol` 0.1 request with
`unsupported_version` and keeps serving. This journey covers the transports the
raw-stdio conformance runners do not reach: the multi-session hub over stdio and
HTTP in Go, Rust and Zig, and the Zig provider over stdio, HTTP and a composed
`agent,provider` connection. Use the isolation in `SKILL.md`; build Zig and Rust
on a build host when the laptop has no toolchain.

```sh
zig build --build-file zig/build.zig -Doptimize=ReleaseSafe
cargo build --manifest-path rust/Cargo.toml -p oxap-serve --bin oxap-rust-hub
go build -o /tmp/goxap ./go/cmd/goxap
python3 .claude/skills/verify/scripts/retired-wire-transports.py \
  --goxap /tmp/goxap --rust-hub rust/target/debug/oxap-rust-hub --oxap zig/zig-out/bin/oxap
echo "exit=$?"
```

Require `exit=0`, `0 failure(s)` and a `PASS` line for each check. On hub stdio
the refusal is the plain transport error on the outer numeric id, with no nested
envelope, even when the nested request has no id. On hub HTTP a nested id earns
`400` with one `oxap` 0.2 `error.response` replying to it, and no id falls to
`schema_invalid`. The provider answers one `oxap.model-provider-core` `error`
carrying `protocol_versions: ["0.2"]`, `200` over HTTP. On a composed connection
the retired provider spelling reaches the provider and the agent spelling
reaches Agent Control.

To see it bite, drop the retired check from one transport and require its
`PASS` line to read `FAIL`.
