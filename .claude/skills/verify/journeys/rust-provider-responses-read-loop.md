# Rust OpenAI Responses read loop

`stream_responses` in `oxap-provider` reads a Responses API body and emits
provider events, ported from the response handling and read loop of
`runThread` in `zig/src/providers/openai_responses_api.zig`. A refused
request takes the error summary of `zig/src/providers/error_detail.zig`.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test responses_read_loop --test google_read_loop --test ollama_read_loop)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `responses_read_loop` test must pass and show that:

- a 200 body still streams to `done`, and a failed read or a cancel ends in
  its error;
- a refused request is one error, `<provider> request failed: HTTP <status>`,
  with ` (<type>: <message>)`, ` (<message>)` or ` (<type>)` from an error
  object, ` (<text>)` from an error string, or else from a top level
  `detail`, then `message`;
- a summary naming `max_tokens`, `max_completion_tokens`,
  `max_output_tokens` or `maxOutputTokens` ends with
  `; set this model's max_tokens in providers.json`;
- a body that is not JSON, not an object, empty, an empty message, a non
  string non object error, unreadable or over 8192 bytes adds no detail.

The Google and Ollama read loop tests must still pass, since all three share
the bounded error body read. No provider is contacted.
