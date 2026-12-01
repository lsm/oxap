# Rust Anthropic Messages request headers

`oxap-provider` builds the Anthropic request headers with
`build_anthropic_headers` and maps a thinking level onto options with
`anthropic_thinking_for_level`, ported from `BuildAnthropicHeaders` and
`AnthropicThinkingForLevel` in `go/internal/provider/anthropic_request.go`.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test anthropic_headers)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `anthropic_headers` test must pass and show that:

- an ordinary key goes out on `x-api-key` with the plain beta flags and no
  `authorization`;
- an OAuth key (`sk-ant-oat`) goes out as a bearer with the OAuth beta flags,
  the browser-access, Claude Code user agent and `x-app` headers, and no
  `x-api-key`;
- an empty key sends no key header but still the plain beta flags;
- `anthropic-version` and `content-type` are always present;
- a model header is appended only when no header of that name (any case) is
  already set;
- `off` and an empty level disable thinking whatever the budgets say, each
  other level maps to its effort (`xhigh` to `max`) and default budget, a
  configured budget wins, and a zero or unknown budget leaves none.

No provider is contacted.
