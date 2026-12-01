# Rust OpenAI-compatible request body

`oxap-provider` builds the chat-completions request body with
`build_openai_body`, ported from `BuildRequestBody` in
`go/internal/provider/request.go`.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test request)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `request` test must pass and show that:

- the merge decides `stream_options`, the max-tokens field name, `store`,
  strict tools, the developer role and whether an effort is sent at all;
- the caller's max tokens win over the model's, Kimi takes a temperature only
  at exactly 1.0, and DeepSeek and Command Code efforts map to their vendor's
  values;
- tool choice is spelled four ways and only beside tools, and a missing tool
  schema becomes `{}`;
- a text user turn is a string, text parts join with a newline unless an image
  makes them an array, and only the last user turn carries `cache_control`
  under an OpenRouter Anthropic model;
- a tool result whose call no assistant made is dropped, unless no assistant
  made any call; a result names its tool and a run of results is padded with
  empty assistant turns only where the merge asks; a result's images follow
  the run as one user turn.

The body runs the history through the pre-transform first; its checks are in
`rust-provider-pretransform.md`. No provider is contacted.
