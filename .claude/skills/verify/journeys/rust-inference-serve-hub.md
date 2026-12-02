# Rust hub serves the provider profile

`oap-rust-hub serve provider --stdio` serves `model-provider-core` over
newline JSON with `oxap-inference-serve`'s runner, discovering models at start
from the environment's credentials and from the credential store (the keychain
service, falling back to `$HOME/.oxap/auth.json`). A create for a provider
still awaiting a credential is refused `credential_missing`, or
`provider_unavailable` once a key is stored but its models are not loaded. It answers `provider.describe.request`
and `provider.models.list.request` with the providers and models it serves (an
unknown `provider_id` draws `model_not_found`). It answers
`inference.create.request` and streams each accepted inference on its own
worker, so a second create is dispatched while the first streams. Every other request type gets a correlated
`error` envelope, and a control frame gets `<control>.error` (`specimen.error`
with `unsupported` for a specimen request). A line that is not a JSON object, is
over the frame limit, declares neither `protocol` nor `control`, or is an
envelope with no `id` ends the process non-zero, as `drafts/provider-stdio.md`
classifies it. stdin EOF, SIGINT and SIGTERM all stop reading and wait up to
ten seconds for every accepted inference to settle; one still open after that
exits non-zero.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-serve --test provider --test provider_stored)
(cd rust && cargo build --locked -p oxap-serve --bin oap-rust-hub)
OAP_RUST_HUB_BIN="$PWD/rust/target/debug/oap-rust-hub" \
  go test ./go/internal/inferenceserve -run 'TestInferenceTracesMatchRustHub' -count=1 -v
OAP_OAPX_BIN=/absolute/path/to/oxap OAP_RUST_HUB_BIN="$PWD/rust/target/debug/oap-rust-hub" \
  go test ./go/internal/inferenceserve -run 'TestRustHubCatalogMatchesOapx' -count=1 -v
```

Require all five `TestInferenceTracesMatchRustHub` subtests to report `PASS`,
not `SKIP`. Each subtest starts the hub against a loopback provider and requires
the hub's trace to equal the Go runner's, apart from ids and timestamps. CI also
runs the oxap comparison (`TestInferenceTracesMatchOapx`) in the same step, so
all three trees are held to one trace.

`TestRustHubCatalogMatchesOapx` must report `PASS`, not `SKIP`. It asks both
binaries to describe and list models against the same loopback provider, with
the DeepSeek key only in a throwaway `$HOME/.oxap/auth.json` under a unique
keychain service, then to create an inference for Anthropic, which has no
credential, and requires equal answers apart from ids and `capability_revision`, which must
be present and the same across a tree's describe and list answers. Four
descriptor members differ on purpose, because the Rust hub does not serve them
yet, and the test pins the Rust values: `snapshot_policies` is `["never"]`,
`answers_sync` is `false`, `credential_grant` is `none`, and there are no
`grant_kinds`.

Setting `OAP_RUST_HUB_BIN=/bin/cat` must fail the test, which proves it reads
the binary's output.

For the signal path, start the hub with stdin held open by a FIFO and no
provider credentials in its environment, send it SIGTERM, and require exit 0
within the window.

Specimens, cancel, sync, credential grants, the Codex CLI credential import and
refreshing an expired stored OAuth token are not served yet; neither are `compatibility`,
`cost`, `family`, `release_date` and `lifecycle`, which oxap publishes from data
the Rust discovery does not carry.
