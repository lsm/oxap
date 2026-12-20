# Read response limits in Rust

`oxap-inference-serve` records the rate-limit headers of every Anthropic
Messages, OpenAI Chat Completions and OpenAI Responses attempt, and
`Runner::usage` adds them to the endpoint reading. The replay uses the same
headers and clock readings as the [Go one](go-header-usage.md).

Run from the repository root:

```sh
(cd rust && cargo test --locked -p oxap-provider --test rates)
(cd rust && cargo test --locked -p oxap-inference-serve --test provider_usage --test send)
(cd rust && cargo test --locked -p oxap-serve --test provider_reload)
(cd rust && cargo clippy --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

Expect every test to pass, seven of them in `rates`. They show:

- The exhausted Anthropic requests meter expires at 5,000 ms and its two token
  meters at 60,000 ms. An invalid reset uses the same fallback as a missing
  one. OpenAI requests expire at 1,500 ms and tokens at 62,000 ms.
- `ProviderValidator` accepts each reading, alone and beside an endpoint meter.
  When the endpoint refresh failed, both kinds are stale.
- Another credential or provider sees no meters. After a login is
  renewed, a usage read shows the new login's meters without a reload.
- `Runner::granted_usage` reads only a live grant's own meters. A missing,
  expired or mismatched grant is `credential_missing`. It sends no request.
- A 429 that is retried still records its limits, over loopback, on each of the
  three wires. The Google wire records none.
- Reloading the models keeps the recorded limits.

No provider or credential store is contacted. The Rust serve binding does not
answer `provider.usage.request` yet, so there is no service step to run.
