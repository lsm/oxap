# Rust native MCP session catalog

Run the native agent loop against a recording model and configured process and
HTTP MCP fixtures. CI runs these commands from the repository root.

```sh
cargo build --manifest-path rust/Cargo.toml -p oxap-tools --example mcp_endpoint
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-agent --example mcp_session
NODE_ENV=test python3 .claude/skills/verify/scripts/rust-mcp-endpoint.py rust/target/debug/examples/mcp_endpoint rust/target/debug/examples/mcp_session
```

Require exit 0, `PASS`, and an `agent_exit=0` line with
`sources=local,remote model_tools=native,mcp_local_probe,mcp_remote_echo isolated=native collision=refused requests=4`.
The recording model receives the same MCP names, descriptions and schemas as the
session catalog, alongside its original tool. A second session gets only its
original tool, and a collision is refused before the model is called. The HTTP
fixture sees initialize, initialized, list, and session deletion on drop.
The native session run requires no tool invocation or credentials. The separate
bridge runs in the same script exercise tool invocation.
