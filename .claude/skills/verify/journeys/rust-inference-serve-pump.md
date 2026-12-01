# Rust inference-serve stream pump

`oxap-inference-serve`'s `State::pump` turns one provider event into the
`model-provider-core` envelopes it owes, ported from
`go/internal/inferenceserve/pump.go`, and settles the terminal with the
`Usage` from `rust-inference-serve-usage.md`.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-inference-serve --test pump)
(cd rust && cargo clippy -p oxap-inference-serve --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
go test ./go/internal/inferenceserve
```

Both suites must pass. The Rust test must show turns streamed through
`OpenAiStream` (reasoning then text, Kimi, an empty reply) and a hand-built
text-then-tool-call turn each pumping a trace `ProviderValidator` accepts;
cached input reported apart from the rest of the usage; tool-call arguments
reaching the wire byte for byte; a reasoning part carrying its signature; an
HTTP 401 in a failure reason settling `credential_rejected` and a cancel
`aborted`; every part gate refusing without consuming a sequence; and nothing
but a keepalive accepted after a terminal.

The runner that drives the pump is unverified until its slice lands.
