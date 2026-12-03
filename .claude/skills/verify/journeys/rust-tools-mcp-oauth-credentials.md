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
SSE ping replies. The first session deletion gets a 401 and must renew and
retry. Two later discovery attempts in one process fail after the server
revokes the refresh token. Only the first attempt sends a renewal request.
Finally, a process with an unavailable Keychain and an expired synthetic
file login reports that sign-in is required without requesting renewal. With a
writable Keychain, that same login migrates and renews once.

Expect exit 0, `result=echoed:hello`, `refreshes=3`, `closes=2`,
`denied_refreshes=1`, `unavailable_keychain_exit=1`,
`unavailable_keychain_refreshes=0`, `file_migration_exit=0`,
`file_migration_refreshes=1` and `keychain_cleanup_exits=0,0`. The probe uses
unique Keychain services and deletes both items afterward. Login uses a throwaway state home. The sandbox prevents
access to the usual state directory and restricts network access to loopback.
The subprocess environment contains no provider credential variables.

The CI fixture in `mcp_oauth_login.rs` also reports a transient Keychain
read error with a stale file login present. Renewal must return the read
error and leave the current Keychain login usable.
