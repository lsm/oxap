# Rust provider stream reducer

`oxap-provider`'s `OpenAiStream` turns OpenAI-compatible chunk data into the
provider event stream, ported from the reducer half of
`go/internal/provider/stream.go` (`streamState`: `emitFor`, `close`,
`finish`). This slice assembles text and reasoning parts; tool calls and the
read loop land in later slices.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test stream)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
go test ./go/internal/provider
```

Both suites must pass. The Rust test must show a zero-usage `start` naming
the model; every delta inside one part between its start and its end, with the
end carrying the whole text; parts indexed in wire order; an empty stream
ending with one empty text part; the reasoning field name as the thinking
signature; Kimi reasoning held back to one delta after the text; and the
terminal backfilling a zero total, pricing usage from the model's rates and
keeping the finish reason.

Tool calls, reasoning details, keepalive, cancellation and reading from a
byte source are unverified until their slices land.
