# Rust native MCP session catalog

Run the native agent loop against a recording model and configured process and
HTTP MCP fixtures. CI runs these commands from the repository root.

```sh
cargo build --manifest-path rust/Cargo.toml -p oxap-tools --example mcp_endpoint
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-agent --example mcp_session
NODE_ENV=test python3 .claude/skills/verify/scripts/rust-mcp-endpoint.py rust/target/debug/examples/mcp_endpoint rust/target/debug/examples/mcp_session
```

Require exit 0, `PASS`, `agent_exit=0`, and five HTTP requests. The consumer
prints these observations:

```text
native_source_id=oxap reserved=refused
sources=local,remote model_tools=native,mcp_local_probe,mcp_local_echo,mcp_remote_echo isolated=native collision=refused
permissions=external-asked,destructive-refused,no-gate-refused,native-allowed
calls=process,http cancellation=observed close=process,http
```

An attachment claiming the native source ID `oxap` is refused at session open.
The recording model receives the same MCP names, descriptions and schemas as the
session catalog, alongside its original tool. A second session gets only its
original tool, and a collision is refused before the model is called. The HTTP
fixture sees initialize, initialized, list, the approved tool call, and
session deletion. The destructive tool produces a refusal without a prompt.
The two external tools prompt when an approver is configured and produce the
result from their own source when approved. Without a gate, all MCP tools are
refused. The caller still answers the native tool. The process fixture observes
cancellation for the pending request ID. Dropping the session reaps the
process while the caller still holds the run.
