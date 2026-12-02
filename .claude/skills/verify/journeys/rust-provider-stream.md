# Rust provider stream reducer

`oxap-provider`'s `OpenAiStream` turns OpenAI-compatible chunk data into the
provider event stream, ported from the reducer half of
`go/internal/provider/stream.go` (`streamState`: `emitFor`, `close`,
`finish`): text, reasoning and tool-call parts. `stream_openai` drives it
from a byte source, ported from the read loop of Go's `Stream`.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test stream --test stream_tools --test read_loop)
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

The `stream_tools` test must show each tool call opening, streaming its
arguments and ending at one content index before the next part starts, its
end partial holding only the content before it; content indices following
arrival while the API index keys the call, so a repeated start stays one
part; arguments for a call that already ended failing the stream with no
`done`; and an encrypted reasoning detail signing only the call it names
while that call is open, on its end event and the terminal alike.

The `read_loop` test must show a frame split across two reads reassembled
into one `done`; a cancel before the first read reading nothing, and a cancel
between two frames of one read stopping before the second, each ending with
`request cancelled` and no `done`; a failed read ending with `read error`; an
oversized line ending with `sse line too large`; late tool arguments stopping
further reads; a chunk carrying a non-null `error` ending the stream with
`provider stream error: <message>`, or the error's JSON when it has no message,
as `runThread` in `zig/src/providers/openai_completions_api.zig` does, while a
null error or a chunk that is not JSON is skipped; and a keepalive emitted before a read once the ping interval
has passed since the last one, never when the interval is zero.
