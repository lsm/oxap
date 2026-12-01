# Rust Ollama request URL and stream line

`oxap-provider` resolves where an Ollama chat request goes with
`ollama_request_url` and reads one line of the streamed NDJSON reply with
`parse_ollama_line`, ported from `streamOllama` and `parseLineExtended` in
`zig/src/providers/ollama_api.zig`.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test ollama_stream)
(cd rust && cargo clippy -p oxap-provider -p oxap-provider-catalog --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `ollama_stream` test must pass and show that:

- the model's base URL wins over `OLLAMA_BASE_URL`, which wins over
  `https://ollama.com` when the caller holds an API key, and then
  `http://127.0.0.1:11434`; an empty value counts as unset; trailing slashes
  are dropped and an `/api/chat` already present is kept;
- a line yields its non-empty `content`, its tool calls with the `arguments`
  JSON text as sent (key order kept, `{}` when absent), `prompt_eval_count`
  and `eval_count`, and `done_reason`, where `length` and `stop` map to a stop
  reason and anything else leaves it unchanged;
- a blank, malformed or non-object line is skipped.

Folding lines into stream events and the HTTP read loop are unverified until
their own journeys land. No live Ollama server is contacted.
