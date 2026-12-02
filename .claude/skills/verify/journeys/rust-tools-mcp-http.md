# Rust MCP HTTP transport

Run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-tools --test mcp_http
```

`tests/mcp_http.rs` serves `oxap_tools::mcp_http::call` from a loopback HTTP
server on `127.0.0.1:0`, as Zig's `mcp_http.callWithCredentials` is spoken to.
A JSON reply returns its body and the `Mcp-Session-Id` the server named; the
request carries `Accept`, `Content-Type`, the session, `MCP-Protocol-Version`
once initialized, the configured headers and `Bearer` access, and a DELETE
carries no body. A 401 comes back `unauthorized` with its `WWW-Authenticate`
challenge, or with rejected access; any other failing status is `HttpFailure`.
A mismatched id is `InvalidResponse`, and a timeout or cancel returns at once.

To see a test can fail, drop the `MCP-Protocol-Version` header in `send`: the
first test then fails. Restore it after.

No credentials, providers or external network are used. Run the shared
baseline in `SKILL.md` as well.
