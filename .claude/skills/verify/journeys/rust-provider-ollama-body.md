# Rust Ollama request body

`oxap-provider` builds the Ollama `/api/chat` request body with
`build_ollama_body`, ported from `buildBody` in
`zig/src/providers/ollama_api.zig`.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test ollama)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `ollama` test must pass and show that:

- a system prompt, a user turn with an image, an assistant turn with thinking,
  text and a tool call, and a tool result with an image produce the whole body
  Zig sends, with `images` holding bare base64 and `options` holding
  `temperature` and `num_predict`;
- aborted and failed assistant turns and a result for an unknown call id are
  dropped, and `num_predict` falls back to the model's `max_tokens`;
- tool arguments a cut-off reply left unfinished go back as `{}`.

The builder takes a context the caller has already pre-transformed; the
pre-transform, the request URL, streaming and the NDJSON reader are unverified
until their own journeys land. No live Ollama server is contacted.
