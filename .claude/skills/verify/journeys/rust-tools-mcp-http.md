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

For an event-stream reply, the fixture keeps the first POST open while it
waits for the client's answer to a ping and a method it does not support.
Check that both answers arrive by POST with the session and configured headers,
that an unrelated response is skipped, and that the matching response returns
while the stream is still open. The fixture also checks premature stream
closure, cancellation without a late answer, and a notification sent without
waiting for the server's HTTP response. After a cancel the fixture writes a
ping the client never reads, so the client's close reaches the server as a
clean end of stream or as a connection reset, depending on timing; both mean
the connection closed, and a read that times out instead fails the test.

To see a test can fail, drop the `MCP-Protocol-Version` header in `send`: the
first test then fails. Restore it after.

The bridge fixture passes a temporary state home and a unique Keychain
service. No credentials, providers or external network are used. Run the shared
baseline in `SKILL.md` as well.
