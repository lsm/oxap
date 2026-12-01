# Rust Z.AI presets and evidence request

`oxap-provider` carries the Z.AI China Coding Plan presets and the evidence
probe, ported from `go/internal/provider/zai.go` and
`go/internal/provider/evidence.go`: preset lookup and validation, the request
body sent on each wire, the check of the streamed reply, and `run_evidence`,
which sends the request over HTTP(S).

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test zai --test evidence)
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

The `evidence` test runs `run_evidence` against a loopback fake server and must
show that:

- each wire POSTs to the base joined with its path, as JSON with `stream: true`,
  with `x-api-key` and `anthropic-version` on Messages and a bearer
  `Authorization` on the others, and a complete stream yields its events;
- an empty credential or invalid preset fails before any connection;
- a non-2xx status, a non-SSE media type, malformed SSE, a stream with no
  completion marker and a body over 1 MiB each fail, keeping the status;
- a redirect is reported with its status and never followed, so the credential
  does not reach the target (following redirects must fail this test);
- a server that never answers fails at the caller's timeout.

No provider is contacted; the TLS path is not exercised.
