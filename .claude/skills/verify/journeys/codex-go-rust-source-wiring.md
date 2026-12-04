# Codex MCP configuration in the Go and Rust adapters

With the shared setup and verification mutex, build the two consumers from the
repository root and run them with the pinned Codex executable.

```sh
scratch=$(mktemp -d)
go build -o "$scratch/go-codex-source-wiring" .claude/skills/verify/scripts/fixtures/codex-source-wiring.go
cargo build --manifest-path rust/Cargo.toml -p oxap-adapter-codex-appserver --example source_wiring
python3 .claude/skills/verify/scripts/codex-source-wiring.py "$(command -v codex)" \
  "$scratch/go-codex-source-wiring" rust/target/debug/examples/source_wiring
```

Each consumer passes a host-resolved MCP source to the adapter's open, runs
a turn, closes the app-server, then reopens the same thread with a rotated
endpoint and header. Codex uses isolated state and loopback fixtures.
Expect two completed turns, two authenticated catalogs, one durable thread
and zero bearer canaries in the output or Codex home per adapter.
