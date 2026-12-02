# Rust OAuth HTTP transport

After changing `rust/auth/src/http.rs`, run, with `cargo`:

```sh
(cd rust && cargo test -p oxap-auth --test http)
```

Each test starts a one-shot HTTP server on `127.0.0.1` and points
`HttpTransport` at it, so nothing contacts a provider or reads a credential.
All five must pass: a token post carries its body, its content type and
`accept: application/json`; an error status comes back with its body instead
of failing; the Copilot post and get send exactly the headers given; a reply
over 8 KiB is refused as `InvalidData`, as Zig caps OAuth replies at 8192
bytes; and a closed port is a transport error. Requests time out after 30
seconds, also as in Zig.
