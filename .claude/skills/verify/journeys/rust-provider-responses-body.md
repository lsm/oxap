# Rust OpenAI responses request body

`oxap-provider` builds the OpenAI `/responses` request body with
`build_responses_body`, ported from `buildRequestBody` in
`zig/src/providers/openai_responses_api.zig`. The same builder serves the
`openai-codex-responses` wire.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test responses)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `responses` test must pass and show that:

- a conversation becomes `input` items: a system prompt, `input_text` and
  `input_image` data URLs, assistant text as a message, a tool call as
  `function_call` with cut-off arguments replaced by `{}`, and a tool result
  as `function_call_output` followed by a user message per image; thinking,
  aborted turns and orphaned results are dropped;
- a Codex body carries `instructions` (the system prompt or the default) and
  `store: false`, and no `max_output_tokens`;
- reasoning hosts get a `developer` prompt, `reasoning.effort` normalised as
  Zig does (`minimal` to `low`, `off` dropped, `none` kept), a `summary`, and
  `include: ["reasoning.encrypted_content"]`;
- a model named `gpt-5*` without reasoning enabled gets the juice message;
- tools carry `strict: false` only on OpenAI, Codex, a transparent proxy or an
  explicit `supports_strict_mode`, and `store: false` goes to OpenAI, Codex and
  a `supports_store` compat;
- `service_tier` is sent only when chosen; a session id becomes
  `prompt_cache_key` whenever a retention other than `none` is set; and long
  retention adds `prompt_cache_retention: "24h"` only on OpenAI or a
  transparent OpenAI proxy.

Pruning images for a model
without image input, the request URL and headers, the event parser and the
stream reducer are unverified until their own journeys land. No live OpenAI
endpoint is contacted.
