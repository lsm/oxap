# Rust provider SSE parser

`oxap-provider`'s `SseParser` frames a provider's server-sent event stream. It
is a port of `go/internal/provider/sse.go` and must frame every input the same
way, with the same limits and error spellings.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test sse)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
go test ./go/internal/provider -run 'SSE|Blank|Data|Event|Colon|Carriage|Framing|Byte|Limit|Reset'
```

Both suites must pass. The Rust test must show that a blank line ends an event,
data lines join with a newline, an event type with no data carries over, CR,
LF and a CRLF split across chunks are each one delimiter, every chunk split of
one fixture yields the same single event, and the line and event limits accept
exactly the limit and refuse one byte over, with `sse line too large` and
`sse event too large`.

The parser does no I/O, so no live stream is verified here.
