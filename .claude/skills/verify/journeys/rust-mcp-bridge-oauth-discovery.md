# Rust MCP bridge OAuth discovery

On Linux, run the bridge consumer against the same loopback fixture as the
served Zig OAuth discovery journey:

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-tools --example mcp_endpoint
NODE_ENV=test python3 .claude/skills/verify/scripts/rust-mcp-bridge-oauth-discovery.py rust/target/debug/examples/mcp_endpoint
```

Expect exit 0 and `PASS`. The consumer exits 1 in both cases. Valid metadata
produces three requests (MCP initialize, protected-resource metadata, then
authorization-server metadata) and still requires sign-in. Metadata naming
another resource stops at two requests and reports the resource mismatch.
The script asserts the exact request sequence and redacted error output.
The fixture uses a throwaway state home and no credentials.
Run `oxap-mcp-oauth-discovery.md` for the Zig side of the comparison.
