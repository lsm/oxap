# Rust OpenAI responses request URL and headers

`oxap-provider` builds the `/responses` request URL with
`responses_request_url` and its headers with `build_responses_headers`,
ported from `runThread`, `responsesWireForModel` and `sessionHeaderFor` in
`zig/src/providers/openai_responses_api.zig`. The catalog side is
`Catalog::model_request_url` (Zig `joinModelUrlOwned`) and
`Catalog::session_header`.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test responses_request)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `responses_request` test must pass and show that:

- the URL drops trailing slashes, keeps a `/v1/responses` or `/responses`
  suffix already present, and uses `/responses` for the Codex wire;
- a base ending in `/v1`, or a catalog endpoint that carries its version,
  gets no second `/v1`;
- a key goes out as `authorization: Bearer`, an empty key sends none, and
  `content-type: application/json` is always there;
- an OpenCode Go request names its conversation on `x-opencode-session` and
  sends the oapx user agent, and an OpenCode Zen one sends neither;
- a model header is added only when no header of that name (any case) is set.

The conversation id is the caller's: deriving one from the context when no
session id is given is not ported yet. No provider is contacted.
