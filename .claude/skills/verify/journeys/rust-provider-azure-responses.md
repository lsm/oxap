# Rust Azure OpenAI Responses request

`oxap-provider` builds an Azure OpenAI Responses request with
`build_azure_body`, `azure_request_url` and `build_azure_headers`, ported from
`buildBody`, `runThread` and `streamAzureOpenAIResponses` in
`zig/src/providers/azure_openai_responses_api.zig`. The response stream is the
shared Responses one, `stream_responses`.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test azure)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `azure` test must pass and show that:

- tools go out with `strict: true`, the system prompt as a `system` role item,
  and an empty prompt or tool list is left out;
- user text and parts, assistant text and tool calls, and tool results (text
  joined, each image as its own user message) keep their order, and thinking
  is dropped;
- `max_output_tokens` is the caller's limit, else the model's;
- the URL base is the model's, then `AZURE_OPENAI_BASE_URL`, then
  `https://<AZURE_RESOURCE_NAME>.openai.azure.com`, with none giving no URL,
  and a trailing slash or an `/openai`, `/openai/v1` or full suffix already
  on the base is not repeated;
- the key goes out as `api-key`, never `authorization`, and a model header is
  added only when no header of that name (any case) is set.

No provider is contacted.
