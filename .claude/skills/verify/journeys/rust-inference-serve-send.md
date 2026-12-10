# Rust inference-serve send and stream

`oxap-inference-serve`'s `Runner::stream` sends a launched create to the
provider and pumps its reply into envelopes, as
`go/internal/inferenceserve/runner.go`'s `stream` and `send` do.
Each test stands up a loopback HTTP server, so no provider or key is involved.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-inference-serve --test send)
(cd rust && cargo clippy -p oxap-inference-serve -p oxap-provider-catalog --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
go test ./go/internal/inferenceserve -run 'TokenCap|AnthropicReply|Cancelled'
```

Both suites must pass. The Rust test must show:

- Both wires post to the catalog's request path with JSON content type, an SSE
  accept, their own credential header and the catalog's extra header.
- An endpoint whose catalog entry names a session header gets the
  conversation id under it on both wires, as Zig's completions and Anthropic
  providers send it, and an endpoint naming none gets no such header.
- The same endpoint gets `user-agent: oxap/<crate version>` on both wires and
  one naming no session header gets none, as Zig sends its client agent. Kimi's completions requests get
  `claude-code/0.1.0` instead, as `zig/src/providers/openai_completions_api.zig`
  does.
- Copilot completions post to `/chat/completions` with Copilot's editor,
  integration, intent and API-version headers. An assistant turn sets
  `x-initiator: agent`; user and tool-result turns set `user`. An image in a
  user turn or tool result adds `copilot-vision-request: true`.
- A streamed reply settles `inference.completed` with its text.
- An `openai-responses` model posts the Responses body (`model`, `stream`,
  `input`) to `/v1/responses` with its bearer key and settles completed with
  the streamed text, and `provider.describe` publishes it on the
  `openai-responses` wire (`rust/serve/tests/provider.rs`). A create on this
  wire carrying temperature or tool choice is refused `unsupported_feature`
  (`rust/inference-serve/tests/runner.rs`), because the Responses body carries
  neither and `drafts/model-provider-core.md` refuses a member rather than
  dropping it. Zig's Responses body omits both.
- A `google-generative-ai` model, and one on its `google-gemini-cli` alias,
  posts the generateContent body (`contents`, `generationConfig` with the
  request's temperature) to `/v1beta/models/<id>:streamGenerateContent?alt=sse`
  with `x-goog-api-key` and no bearer, and settles completed with the streamed
  text. `provider.describe` publishes both as wire `other` with their
  `wire_id`, and their model refs read `google/other:<wire_id>@<id>`. In Zig
  the alias is the same Google stream under a second registry name.
- An `ollama` model posts the chat body (`model`, `messages`, `options` with
  the request's temperature) to `/api/chat`, with a bearer key only when one
  resolved, as `zig/src/providers/ollama_api.zig` does, and settles completed
  from the NDJSON reply. `provider.describe` publishes it as wire `other`,
  `wire_id` `ollama-chat`, framing `ndjson`. A create carrying tool choice is
  refused `unsupported_feature`, because the Ollama body has no such field.
- A non-2xx reply fails naming the provider and status, with Go's code for
  that status. Generic Chat Completions accepts only HTTP 200. The
  [generic chat HTTP errors journey](generic-chat-http-errors.md) checks this
  and the 8 KiB error detail limit against Zig.
- A refusal whose error names `max_tokens`, `max_completion_tokens`,
  `max_output_tokens` or `maxOutputTokens` ends with
  `; set this model's max_tokens in providers.json`, on both wires, as
  `zig/src/providers/error_detail.zig` does. Go's runner has no such hint.
- A retryable refusal is sent again, as Zig's providers do with
  `zig/src/utils/retry.zig`: a 503 then a 200 settles completed after two
  requests, a 500 or 503 fails after four, a 429 after nine, and a 400 is sent
  once. The test runner sets the maximum retry delay to zero so no test waits.
- An Anthropic body with no events fails with the error it carries.
- An unreachable provider fails `provider_unavailable`, naming the provider.
- A create cancelled before the reply settles `aborted` and sends nothing, and
  one cancelled mid-stream settles `aborted`.
- `Runner::turn` and `Runner::transmit` send the same request without an
  envelope state: provider events go to the caller, a failure comes back as its
  return value, and the turn's own session id fills the session header. An API
  no wire serves is refused without a request.

The generic chat journey checks how the endpoint folds a provider error body
into its message. The hub's conformance run is covered by the
[provider hub journey](rust-inference-serve-hub.md).

## Copilot over provider stdio

```sh
python3 .claude/skills/verify/scripts/rust-copilot-wire.py --output-dir /tmp/oxap-copilot-wire-<unique-name>
```

The standalone consumer runs the real Rust provider stdio endpoint with a
preloaded model and an in-memory credential for each provider. It posts user
and assistant turns to a loopback Copilot peer and a user turn to a DeepSeek
control. Require `passed=3/3` and exit 0. Inspect `results.json` for the
outgoing paths, headers and terminal replies. Model discovery, live GitHub
acceptance and image input over provider stdio are outside this journey.
