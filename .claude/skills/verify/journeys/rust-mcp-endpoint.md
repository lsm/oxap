# Rust MCP endpoint bridge

Build the bridge consumer from the current tree and run it against the isolated
loopback server, from the repository root:

```sh
cargo build --manifest-path rust/Cargo.toml -p oxap-tools --example mcp_endpoint
NODE_ENV=test python3 .claude/skills/verify/scripts/rust-mcp-endpoint.py rust/target/debug/examples/mcp_endpoint
```

Require exit 0, `consumer_exit=0 output=hello requests=5`, and `PASS`. The
consumer discovers and calls the remote tool; the server checks protocol
version, session propagation, initialized notification and session deletion.
The fixture uses no credentials or provider. Run the shared baseline too.
