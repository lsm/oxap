# Rust native MCP session catalog

Run the native agent loop against a recording model and configured process and
HTTP MCP fixtures. CI runs these commands from the repository root.

```sh
cargo build --manifest-path rust/Cargo.toml -p oxap-tools --example mcp_endpoint
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-agent --example mcp_session
NODE_ENV=test python3 .claude/skills/verify/scripts/rust-mcp-endpoint.py rust/target/debug/examples/mcp_endpoint rust/target/debug/examples/mcp_session
```

Require exit 0, `PASS`, `agent_exit=0`, and four HTTP requests. The consumer
prints these two observations:

```text
sources=local,remote model_tools=native,mcp_local_probe,mcp_remote_echo isolated=native collision=refused
permissions=external-asked,destructive-refused,no-gate-refused,native-allowed
```

The recording model receives the same MCP names, descriptions and schemas as the
session catalog, alongside its original tool. A second session gets only its
original tool, and a collision is refused before the model is called. The HTTP
fixture sees initialize, initialized, list, and session deletion on drop.
For the permission probe, the process tool declares a destructive hint and
the HTTP tool is external. The destructive tool produces a refusal without a
prompt. The external tool prompts once when an approver is configured and is
dispatched only when approved. Both MCP tools are refused without a gate.
The native tool is dispatched in every case. The probe answers approved calls
at the run's dispatch boundary. The separate bridge runs exercise invocation.
