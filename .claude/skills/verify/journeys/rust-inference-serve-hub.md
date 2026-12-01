# Rust hub serves the provider profile

`oap-rust-hub serve provider --stdio` serves `model-provider-core` over
newline JSON with `oxap-inference-serve`'s runner, discovering models from the
environment's credentials at start. It answers `inference.create.request`
and streams each accepted inference on its own worker, so a second create is
dispatched while the first streams. `inference.sync.request` answers with the
live inference's snapshot, the closed parts plus the open part's text so far,
and with no snapshot once the inference has settled or for an id it never
held. `inference.cancel.request` aborts a live inference (`accepted: true`,
then `inference.failed` with `aborted`) and answers `accepted: false` once it
has settled; a cancel naming no inference is an `invalid_request` error.
Every other request type gets a correlated
`error` envelope, and a control frame gets `<control>.error` (`specimen.error`
with `unsupported` for a specimen request). A line that is not a JSON object, is
over the frame limit, declares neither `protocol` nor `control`, or is an
envelope with no `id` ends the process non-zero, as `drafts/provider-stdio.md`
classifies it. stdin EOF, SIGINT and SIGTERM all stop reading and wait up to
ten seconds for every accepted inference to settle; one still open after that
exits non-zero.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-serve --test provider)
(cd rust && cargo build --locked -p oxap-serve --bin oap-rust-hub)
OAP_RUST_HUB_BIN="$PWD/rust/target/debug/oap-rust-hub" \
  go test ./go/internal/inferenceserve -run 'TestInferenceTracesMatchRustHub' -count=1 -v
```

Require all five `TestInferenceTracesMatchRustHub` subtests to report `PASS`,
not `SKIP`. Each subtest starts the hub against a loopback provider and requires
the hub's trace to equal the Go runner's, apart from ids and timestamps. CI also
runs the oxap comparison (`TestInferenceTracesMatchOapx`) in the same step, so
all three trees are held to one trace.

Setting `OAP_RUST_HUB_BIN=/bin/cat` must fail the test, which proves it reads
the binary's output.

Cancel and sync are compared with oxap rather than Go, which serves neither:
with both binaries built,

```sh
OAP_OAPX_BIN=/abs/path/to/oxap OAP_RUST_HUB_BIN="$PWD/rust/target/debug/oap-rust-hub" \
  go test ./go/internal/inferenceserve -run 'TestInferenceCancelAndSyncMatchBetweenOapxAndRustHub' -count=1 -v
```

must report `PASS`, not `SKIP`. Its provider holds the stream after the first
chunk, so the live sync sees `hel`; the cancel is answered before the stream is
released with an SSE comment.

The release is there for oxap, not the hub. The hub waits for the provider's
next chunk and the abort flag together, so a cancel settles and closes the
provider connection even when the provider has gone silent; the Rust hub test
`a_live_sync_returns_partial_text_and_a_cancel_closes_a_silent_provider`
never releases its provider and requires it to see the hang-up. oxap only sees the flag between reads, so against
a silent provider its cancelled inference never settles. That is a known
divergence on the oxap side.

For the signal path, start the hub with stdin held open by a FIFO and no
provider credentials in its environment, send it SIGTERM, and require exit 0
within the window.

Stored credentials, specimens, `provider.describe` and `provider.models.list`
are not served yet.
