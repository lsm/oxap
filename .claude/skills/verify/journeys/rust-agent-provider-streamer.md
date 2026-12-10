# Rust agent over a provider

`oxap_agent::ProviderStreamer` feeds the native Rust agent loop from the
provider sender that `oxap-inference-serve` already uses for the provider
profile. Each turn takes the runner that is current when it starts, so a login
or model reload applies to the next turn.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-agent --test provider_streamer)
(cd rust && cargo test -p oxap-agent -p oxap-inference-serve)
```

The `provider_streamer` test runs whole agent runs against a loopback HTTP
provider, with no real credential. It must show that a run calls a tool,
replays its result and answers, and that `RunResult::usage` sums every reply;
that the run's own key wins over the resolved one; that a missing credential or
an unserved wire ends the run with its reason and sends nothing; that a refusal
keeps the provider's reason; that a cancel ends a reply still being sent; that
a silent provider is asked three times and fails as a first-byte timeout; that
the reasoning level and thinking budgets reach each wire; and that an anonymous
model with no base URL goes to its catalog endpoint.

To see these bite, change `CODE_ABORTED => REASON_CANCELLED.into()` to
`CODE_ABORTED => failure.message` in `rust/agent/src/provider_streamer.rs`:
`a_provider_that_never_answers_is_asked_again_and_fails_as_a_first_byte_timeout`
must fail. Restore the file afterwards.
