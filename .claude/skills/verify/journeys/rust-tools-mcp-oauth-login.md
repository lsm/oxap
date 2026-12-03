# Rust MCP OAuth login

Run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-tools --test mcp_oauth_login
```

`tests/mcp_oauth_login.rs` serves one loopback MCP server that answers
`initialize` with a 401 challenge and also plays the authorization server. The
test acts as the browser: it reads `redirect_uri` and `state` from the URL
`login` shows and calls the loopback callback with code `abc/123`. A full
sign-in returns the issued tokens, the registered client and an expiry an hour
out; the registration names the shown redirect; the token form carries the code,
and a verifier whose S256 digest is the shown challenge. A server that answers
`initialize` with 200, an authorization server without registration, a
confidential client and a non-Bearer token are each refused.

To see a test can fail, replace `pkce.verifier` with `pkce.challenge` in the
token form: the first test then fails on the digest. Restore it after.

The fixture uses synthetic credentials and loopback only. For stored login
and renewal, also follow the Rust MCP OAuth credentials journey. Run the
shared baseline in `SKILL.md` as well.
