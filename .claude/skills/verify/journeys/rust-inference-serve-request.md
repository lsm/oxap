# Rust inference-serve create request

`oxap-inference-serve`'s `CreateRequest::prepare` reads an `inference.create`
payload into the provider `Context` and tool choice, or refuses it with the
code and words `go/internal/inferenceserve/runner.go` uses, in the same order.
`parse_model_ref` reads `provider_id/wire@model_id` as Go's `ParseModelRef`.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-inference-serve --test request)
(cd rust && cargo clippy -p oxap-inference-serve --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
go test ./go/internal/inferenceserve -run 'ParseModelRef|Refus|SystemAndDeveloper|NullOutputSchema|DegradeKey'
```

Both suites must pass. The Rust test must show the four profile wires parsed and
six malformed refs refused; each unforwarded field refused `unsupported_feature`;
top_p refused before a misplaced tool message and that before an output schema;
a bad tool_choice refused `invalid_request` before any unforwarded field; each
misplaced or image part refused in oapx's words; a null output schema or
reasoning treated as absent; only `inference.snapshot` downgrading a snapshot
policy; and system and developer messages joined by a blank line.

The runner that looks up the model and credential and sends the request is
unverified until its slice lands.
