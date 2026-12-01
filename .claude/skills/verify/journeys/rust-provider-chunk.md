# Rust provider chunk parser

`oxap-provider`'s `parse_chunk` reads one OpenAI-compatible streaming chunk
(the data of one SSE event), ported from the chunk half of
`go/internal/provider/stream.go` (`parseChunkWithUsage` and its helpers, and
`calculateCost`).

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test chunk)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
go test ./go/internal/provider
```

Both suites must pass. The Rust test must show that `[DONE]`, malformed JSON
and an empty `choices` yield an empty chunk; cached prompt tokens come out of
the input; finish reasons map as Go maps them; only the first choice is read;
tool calls win over reasoning and reasoning over content; the first non-empty
reasoning field names the signature; and only an encrypted reasoning detail
with an id and data is kept.

The chunk parser does not assemble a stream. Event order, part indices and
total backfill are unverified until the stream slice lands.
