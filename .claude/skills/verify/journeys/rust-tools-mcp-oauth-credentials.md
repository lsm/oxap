# Rust MCP OAuth credentials

From the repository root in a logged-in macOS session with an unlocked login
Keychain, use the shared Verify mutex and run:

```sh
cargo build --manifest-path rust/Cargo.toml -p oxap-tools --example mcp_endpoint
NODE_ENV=test python3 .claude/skills/verify/scripts/rust-mcp-oauth-credentials.py rust/target/debug/examples/mcp_endpoint
```

The fixture completes the browser callback with synthetic credentials. A new
process uses the saved login, renews it on expiry and retries one rejected tool
call with a newly rotated token. A third process reads the latest login and
calls the tool without another renewal. The server also requires authenticated
SSE ping replies and session deletion.

Expect exit 0, `result=echoed:hello`, `refreshes=2`, `closes=2` and
`keychain_cleanup_exit=0`. The probe uses a unique Keychain service and deletes
its item afterward. Login uses a throwaway state home. The sandbox prevents
access to the usual state directory and restricts network access to loopback.
The subprocess environment contains no provider credential variables.
