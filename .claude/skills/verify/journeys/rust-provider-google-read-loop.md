# Rust Google Generative AI read loop

`stream_google` in `oxap-provider` reads a Gemini response body and emits
provider events, ported from the response handling and read loop of
`runThread` in `zig/src/providers/google_generative_api.zig`. It shares the
pump, keepalive and cancel handling of the other Rust read loops.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test google_read_loop --test ollama_read_loop)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `google_read_loop` test must pass and show that:

- SSE frames split across reads, even inside a character, become the
  reducer's thinking, text and call events and end in `done` with usage and
  cost;
- an empty body ends in `done` with one empty text block;
- a failed read ends in `read failed` and a cancel in `request cancelled`,
  neither followed by `done`;
- a refused request is one error, `google request failed: HTTP <status>`,
  with ` (<status>: <message>)` from the API's error object, or
  ` (<message>)` when it has no status;
- a body that is not that object, has an empty message, fails to read, or
  is over 8192 bytes adds no detail.

The `ollama_read_loop` test must still pass, since both loops share the
bounded error body read. No provider is contacted.
