# Rust Azure OpenAI Responses read loop

`stream_azure` in `oxap-provider` reads an Azure OpenAI Responses body and
emits provider events, ported from `runThread` in
`zig/src/providers/azure_openai_responses_api.zig`. Azure streams the
Responses wire, so a 200 body goes through the same reducer as
`stream_responses`.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test azure_read_loop --test responses_read_loop)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `azure_read_loop` test must pass and show that:

- text deltas and the `response.completed` usage end in `done` with the
  model's api and provider, and an `incomplete` status stops for length;
- a function call comes back as a tool call with stop reason `toolUse`;
- a failed read ends in `read failed` and a cancel in `request cancelled`;
- a refused request is one error, `azure request failed: HTTP <status>`,
  whatever the provider is called, with the same error summary and
  `max_tokens` hint as `stream_responses`.

Divergence from Zig: the Zig loop keeps only text and usage, so it drops the
function calls its own request offers, emits no partial events, and prices
nothing. The Rust loop keeps the full Responses reduction.
