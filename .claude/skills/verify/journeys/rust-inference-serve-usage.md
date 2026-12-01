# Rust inference-serve usage and failure codes

`oxap-inference-serve` reports token usage on an inference's terminal and maps
a provider failure reason to its error code, ported from the `Usage`,
`usageOf`, `FailureCode` and `*WithUsage` halves of
`go/internal/inferenceserve/pump.go` and `mapping.go`.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-inference-serve --test usage)
(cd rust && cargo clippy -p oxap-inference-serve --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The test must show a usage streamed through `OpenAiStream` reporting cached
input apart from the rest with a backfilled total; a zero total summed from
every count and a reported one kept; a completed and a failed terminal
carrying their usage in a trace `ProviderValidator` accepts, and neither
carrying a `usage` member without one; malformed tool-call arguments settling a
protocol violation that keeps the usage; and only an exact HTTP 401/403 or 429
in a failure reason mapped to `credential_rejected` or `rate_limited`.

The stream pump that drives these from provider events is unverified until
its slice lands.
