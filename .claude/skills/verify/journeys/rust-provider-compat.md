# Rust OpenAI-compatible compat merge

`oxap-provider` decides which request fields an OpenAI-compatible host gets
with `merge_compat`, ported from `MergeCompat` and its host detection in
`go/internal/provider/compat.go`.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test compat)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `compat` test must pass and show that:

- a host is matched on a label boundary of the URL's host, never in a path,
  query, suffix or invalid port, and Ollama is loopback on 11434 only;
- an `openai.com` host gets the developer role, the effort, store, strict mode
  and `max_completion_tokens`, and a spoofed or loopback host gets none;
- Mistral, DeepSeek, Z.AI and Qwen hosts refine tool ids, effort and the
  thinking format, and DeepSeek and Command Code models take the effort from
  their own reasoning flag;
- a proxy is transparent only with all three flags on an `openai` model, and a
  model's own compat block wins over every detected default.

The request body that reads the merge and the pre-transform are unverified
until their own journeys land. No provider is contacted.
