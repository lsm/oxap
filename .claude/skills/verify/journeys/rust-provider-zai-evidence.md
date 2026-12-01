# Rust Z.AI presets and evidence request

`oxap-provider` carries the Z.AI China Coding Plan presets and the pure half of
the evidence probe, ported from `go/internal/provider/zai.go` and
`go/internal/provider/evidence.go`: preset lookup and validation, the request
body sent on each wire, and the check of the streamed reply. Sending the
request over HTTP is a later slice.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test zai)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `zai` test must pass and show that:

- there are four presets with distinct ids, each valid and found by its id, a
  caller's copy cannot change the table, and an unknown id is an error naming it;
- the body asks for `Reply with OK.` streamed: `input` on Responses,
  `max_tokens` 8 with a user message on Messages and Chat Completions;
- a base URL that is not http(s), has no host, carries user info, a query or a
  fragment is refused, as is a preset without id or model or with a path that
  does not start with `/` or carries a query;
- event names come from `event:` lines or else the data's `type`, Responses
  completes on `response.completed`, Messages on `message_stop`, and only Chat
  Completions completes on `[DONE]`;
- data that is not JSON, not an object, or has a non-string `type` is malformed.

No provider is contacted.
