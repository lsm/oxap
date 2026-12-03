# Rust MCP OAuth metadata discovery

Run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-tools --test mcp_oauth
```

`tests/mcp_oauth.rs` serves `oxap_tools::mcp_oauth::discover` the protected
resource and authorization server documents from a loopback server, as Zig's
`mcp_oauth.discover` and `scripts/mcp-oauth-metadata.py` do. A valid pair
returns the resource, issuer, endpoints and scope after exactly two fetches.
A mismatched resource or issuer, a plain-http issuer off loopback, a redirect,
metadata over 256 KiB, a server without S256 and a server slower than five
seconds are each refused, with the request count the Zig probe expects.

To see a test can fail, drop the `resource != endpoint` check in `discover`:
the mismatched-resource test then fails. Restore it after.

No credentials, providers or external network are used. Login, token storage
and refresh are not ported yet. Run the shared baseline in `SKILL.md` as well.
