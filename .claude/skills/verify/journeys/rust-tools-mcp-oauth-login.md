# Rust MCP OAuth login

Run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-tools --test mcp_oauth_login
```

`tests/mcp_oauth_login.rs` drives `oxap_tools::mcp_oauth_login::login` against
a loopback MCP and authorization server, as Zig's `mcp_oauth_login.login` is
driven, and plays the browser by calling the loopback callback with the shown
URL's state. A good sign-in registers a public client for the callback, shows an
S256 authorization URL carrying the resource and scope, and sends a token
request whose `code_verifier` hashes to the shown `code_challenge`. A server
that answers `initialize` without a challenge, offers no registration, registers
a client that must authenticate, or issues a non-Bearer token or a negative
lifetime is refused.

To see a test can fail, send the PKCE challenge in place of the verifier in the
token form: the first test then fails. Restore it after.

No credentials, providers, keychain or external network are used. Saving the
tokens to the shared credential store and refresh are not ported yet. Run the
shared baseline in `SKILL.md` as well.
