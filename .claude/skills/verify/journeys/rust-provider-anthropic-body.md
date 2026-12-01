# Rust Anthropic Messages request body

`oxap-provider` builds the Anthropic Messages request body with
`build_anthropic_body`, ported from `BuildAnthropicRequestBody` in
`go/internal/provider/anthropic_request.go`. The request headers are in
`rust-provider-anthropic-headers.md`.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test anthropic)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `anthropic` test must pass and show that:

- `max_tokens` is a third of the model's limit capped at 32000 unless the
  caller sets it, and there is no `stream_options`;
- the system prompt is one cached text block, an empty prompt is absent, and an
  OAuth key prefixes the Claude Code sentence or writes it alone;
- a one-hour cache TTL needs a long retention and either the Anthropic host
  (exact, case-insensitive) or the model's compat flag, and a retention of
  none writes no `cache_control`;
- temperature is dropped only when thinking is emitted at a value other than 1;
- tools carry `input_schema`, tool choice is written even with no tools, and a
  user id goes under `metadata`;
- only the last user turn carries `cache_control`, and a parts turn stays an
  array of text and base64 image blocks;
- an adaptive Opus id declares adaptive thinking with its effort, other Claude
  models get a clamped `budget_tokens` above a 1024 max, and the `deepseek`
  provider label (not its host) gets enabled thinking with its own effort;
- a tool call is a `tool_use` block in the assistant content with its
  arguments as an object input (`{}` when empty), and an assistant image is
  kept only beside a tool use;
- a signed thinking block stays `thinking`, an unsigned one becomes text, and
  an aborted or failed assistant turn is skipped;
- a run of tool results is one user message of `tool_result` blocks with
  `tool_use_id` and `is_error`, whose content is a string for one text part or
  none and blocks otherwise, and a result whose call is not in the
  conversation is dropped, along with a run left empty by that.

No provider is contacted.
