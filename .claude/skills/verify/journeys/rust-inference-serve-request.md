# Rust inference-serve create request

Rust's `CreateRequest::prepare` converts an `inference.create` payload into a
provider `Context` and tool choice, or returns a refusal. `parse_model_ref`
reads `provider_id/wire@model_id`. The Go suite checks its own request handling.
See the [provider stdio binding draft](../../../../drafts/provider-stdio.md)
for endpoint-specific replay behavior.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-inference-serve --test request)
(cd rust && cargo clippy -p oxap-inference-serve --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
go test ./go/internal/inferenceserve -run 'ParseModelRef|Refus|SystemAndDeveloper|NullOutputSchema|DegradeKey'
```

Both suites must pass. The Rust suite checks valid and malformed model refs,
unsupported fields, misplaced content, URL images, and missing tool result
values. It checks that a malformed tool choice is refused first, that
`top_p` is refused before a misplaced tool message, and that the misplaced
message is refused before an output schema. It also checks null output schema
and reasoning options, the snapshot degradation key, and joining system and
developer messages with a blank line.

See [images and tool results through provider stdio](provider-stdio-content.md)
for the real endpoint check.
