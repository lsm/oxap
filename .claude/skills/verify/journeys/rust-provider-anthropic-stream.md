# Rust Anthropic Messages stream reducer

`oxap-provider` applies parsed Anthropic Messages events with
`AnthropicStream` (`start`, `push`, `finish`), ported from `anthropicState` in
`go/internal/provider/anthropic_stream.go`. It reads each payload through
`parse_anthropic_event`; the read loop that feeds it is a separate slice.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test anthropic_stream)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `anthropic_stream` test must pass and show that:

- a text block emits start, one delta per wire delta, and an end carrying the
  whole block;
- signature deltas accumulate onto the thinking block with no event of their
  own, and a thinking end's partial carries every ended part;
- content indexes count completed blocks, not wire indexes, and a delta for an
  unknown block, an unmodelled block type, a ping or a malformed payload is
  skipped;
- a tool-use block joins its `input_json_delta` arguments and ends at its
  position in the final content;
- the total is backfilled from all four usage terms, and `message_delta`
  reassigns the output, prices the usage and sets the stop reason;
- an `error` event ends the stream with its message;
- a stream with no content fails with the empty-response reason, and
  unterminated text still becomes a block.

No provider is contacted.
