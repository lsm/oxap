# Rust request pre-transform

`oxap-provider` rewrites a conversation for its target model with
`pre_transform`, ported from `PreTransform` in
`go/internal/provider/pretransform.go`, and `build_openai_body` runs it first.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test pretransform --test request)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `pretransform` test must pass and show that:

- a tool id loses everything from a pipe, is cut to the limit and has every
  byte outside `[A-Za-z0-9_-]` replaced; a Mistral id is nine stable
  alphanumerics; the call and its result get the same new id;
- an unanswered call gets a `No result provided` error result before the next
  assistant or user turn, only when asked;
- an aborted or failed assistant turn is dropped; thinking from another model
  becomes text, and its signatures are dropped;
- in the body, only an OpenAI host or transparent proxy cuts ids to 40 bytes and
  a Mistral host gets hashed ids.

No provider is contacted.
