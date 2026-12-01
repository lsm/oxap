# Rust Ollama read loop

`oxap-provider` turns an Ollama chat response into stream events with
`stream_ollama`, ported from `streamOllama` in
`zig/src/providers/ollama_api.zig`. The caller passes the HTTP status with the
body.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test ollama_read_loop)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `ollama_read_loop` test must pass and show that:

- a 200 body split across reads, even inside one character, ends in `done`
  with text, tool calls, usage and cost;
- a failed read or a cancel ends in one `error` and no `done`;
- any other status is one `error` and no `start`: `ollama request failed:
  HTTP <n>`, followed by ` (<message>)` when the body is at most 8192 bytes of
  JSON whose `error` member is a non-empty string; an HTML body, an empty or
  nested `error`, a body that fails to read, or a padded body over the limit
  name the status alone.

To prove the status cases bite, change `status != 200`, the 8192-byte filter
or the read-error check in `rust/provider/src/read_loop.rs`; each mutant must
fail the test, and the original must be restored. Retries on a retryable
status are not ported; no live Ollama server is contacted.
