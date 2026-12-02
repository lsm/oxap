# Rust Google Generative AI request

`oxap-provider` builds a Google Generative AI request with
`build_google_body`, `google_request_url` and `build_google_headers`, ported
from `buildBody`, `buildStreamGenerateContentUrl`, `runThread` and
`streamGoogleGenerativeAI` in `zig/src/providers/google_generative_api.zig`.
Choosing a thinking level or budget from a reasoning level, and the response
stream, are later slices.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test google --test ollama)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `google` test must pass and show that:

- user text and parts become `user` contents, images as `inlineData`;
- assistant turns become `model` contents: empty text is dropped, thinking is
  a `thought` part, a tool call is a `functionCall` with unparseable arguments
  sent as `{}`, and each keeps its non-empty `thoughtSignature`;
- an aborted assistant turn and a tool result whose call is unknown are not
  sent;
- a tool result is one `functionResponse` carrying its last text as `result`
  and `error: true` when it failed, followed by its images as `inlineData`;
- a non-empty system prompt becomes `systemInstruction`, tools become one
  `functionDeclarations` group, and `generationConfig` carries the caller's
  limit (else the model's) and any temperature;
- thinking enabled on a reasoning model adds `generationConfig.thinkingConfig`
  with `includeThoughts: true` and the non-empty `thinkingLevel`, else the
  `thinkingBudget`; there is no `thinkingConfig` otherwise, and never at the
  top level, where Zig writes it but the API does not read it;
- a tool choice becomes `tool_config.function_calling_config` (`AUTO`, `NONE`,
  `ANY`, or `ANY` with `allowed_function_names`) only when tools are sent;
- the URL base is the model's, then `GOOGLE_BASE_URL`, then the catalog's,
  followed by `/v1beta/models/<id>:streamGenerateContent?alt=sse`;
- the key goes out as `x-goog-api-key`, and a model header is added only when
  no header of that name (any case) is set.

The `ollama` test must still pass: it shares the dropped-turn rule.

No provider is contacted.
