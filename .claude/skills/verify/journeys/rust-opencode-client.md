# Rust OpenCode HTTP client

Follow shared setup and the verification mutex in SKILL.md. Run from the
repository root.

```sh
(cd rust && cargo test -p oxap-adapter-opencode --test client)
```

Require exit 0. Each test serves canned HTTP/1.1 answers from a loopback
socket and checks the raw request the client wrote: method, escaped path,
`Authorization`, `Content-Type`, and a JSON body written as Go writes it,
with `<`, `>` and `&` escaped and members in Go's order. Answers cover a
`Content-Length` body, a chunked body, a 409 read as a typed conflict, a
foreign session or receipt, an unknown member, a repeated key and a body over
the frame limit.

To see it bite, write the body with `serde_json::to_string` alone: the create
test must fail on the escapes. Skip the chunk-size lines: the session test
must fail. No live OpenCode server is exercised here.
