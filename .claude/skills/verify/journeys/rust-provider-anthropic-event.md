# Rust Anthropic Messages stream event parser

`oxap-provider` reads one Anthropic Messages SSE payload into an
`AnthropicEvent` with `parse_anthropic_event`, and words a stream that ended
with no content with `anthropic_empty_response_reason`, ported from
`parseAnthropicEvent` and `emptyResponseError` in
`go/internal/provider/anthropic_stream.go`. The reducer that applies these
events is a separate slice.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test anthropic_event)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `anthropic_event` test must pass and show that:

- `message_start` reads all four usage terms, a missing term as zero, and the
  cache terms are not taken out of the input;
- a block start names text, thinking or tool use, and only tool use carries an
  id and name; an unmodelled block type or a non-integer index is no event;
- each delta type reads its own member, and an unknown delta type or a missing
  member yields a delta event carrying nothing;
- `message_delta` maps `max_tokens` and `tool_use`, anything else to `stop`,
  and reads the output tokens or zero;
- an `error` event carries its message or the literal default, and pings and
  malformed payloads are no event;
- the empty-response reason is the literal for an empty body, the byte count
  for a body that is not an error, and an error body's own message.

No provider is contacted.
