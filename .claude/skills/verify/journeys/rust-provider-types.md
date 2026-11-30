# Rust provider types

`oxap-provider` is the native Rust model provider client. Its first layer is
the request and response vocabulary ported from `go/internal/provider`
(`types.go`, `Model` in `compat.go`, `Usage` and `Cost` in `events.go`).

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `types` test must pass and show that every role, stop reason and thinking
format renders the same wire string as the Go constants, that an image part
renders `data:<media type>;base64,<data>`, and that a user turn, an assistant
tool call and its tool result build one `Context`.

This layer sends nothing. Requests, streaming, the SSE parser and the
Anthropic and Z.AI APIs are unverified until their own journeys land.
