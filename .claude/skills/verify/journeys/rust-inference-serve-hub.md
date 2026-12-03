# Rust hub serves the provider profile

`oap-rust-hub serve provider --stdio` serves `model-provider-core` over
newline JSON with `oxap-inference-serve`'s runner, discovering models on a
background worker from the environment's credentials and from the credential
store (the keychain service, falling back to `$HOME/.oxap/auth.json`), as oxap
does. It waits up to two seconds for that discovery at start, then reads stdin
whether or not it has finished; a provider whose models have not loaded is not
described yet. A create for a provider still awaiting a credential is refused
`credential_missing`, or `provider_unavailable` once a key is stored but its
models are not loaded, and that refusal reloads the models in the background,
at most once every thirty seconds. A reload keeps the runner's credential
grants, and the connection's end, by any path, releases them all. It answers `provider.describe.request`
and `provider.models.list.request` with the providers and models it serves (an
unknown `provider_id` draws `model_not_found`). It answers
`inference.create.request` and streams each accepted inference on its own
worker, so a second create is dispatched while the first streams.
`inference.sync.request` answers with the
live inference's snapshot, the closed parts plus the open part's text so far,
and with no snapshot once the inference has settled or for an id it never
held. `inference.cancel.request` aborts a live inference (`accepted: true`,
then `inference.failed` with `aborted`) and answers `accepted: false` once it
has settled; a cancel naming no inference is an `invalid_request` error.
Every other request type gets a correlated
`error` envelope, and a control frame gets `<control>.error` (`specimen.error`
with `unsupported` for a specimen request unless the hub was started with
`--specimens`). A line that is not a JSON object, is
over the frame limit, declares neither `protocol` nor `control`, or is an
envelope with no `id` ends the process non-zero, as `drafts/provider-stdio.md`
classifies it. stdin EOF, SIGINT and SIGTERM all stop reading and wait up to
ten seconds for every accepted inference to settle; one still open after that
exits non-zero.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-serve --test provider --test provider_stored --test provider_reload)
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
all three trees are held to one trace. These fixtures put the credential in an
isolated store and direct outbound HTTPS to an unreachable loopback proxy so
the background models.dev download cannot change the listing or its revision.

`TestRustHubCatalogMatchesOapx` must report `PASS`, not `SKIP`. It asks both
binaries to describe and list models against the same loopback provider, with
the DeepSeek key only in a throwaway `$HOME/.oxap/auth.json` under a unique
keychain service, then to create an inference for Anthropic, which has no
credential, and requires equal answers apart from ids and `capability_revision`,
which must be present and the same across a tree's describe and list answers.
One
descriptor member differs on purpose, because the Rust hub does not serve it
yet, and the test pins the Rust value: `snapshot_policies` is `["never"]`.
`answers_sync` is `true` in both, since the hub answers
`inference.sync.request`, and both describe `credential_grant: out_of_band` with
`grant_kinds: ["static"]`.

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

For the signal path, start the hub with stdin held open by a FIFO, no
provider credentials in its environment, `HOME` set to a throwaway directory
and `OXAP_KEYCHAIN_SERVICE` set to a unique name, so it reads no real
credential store and probes no stored provider before serving. Send it
SIGTERM and require exit 0 within the window. A signal sent during the
two-second startup wait is honoured once the wait ends.

To see that a silent provider no longer holds startup, run

```sh
python3 .claude/skills/verify/scripts/rust-hub-silent-provider.py "$PWD/rust/target/debug/oap-rust-hub"
```

It starts the hub with a throwaway `HOME` and keychain service,
`DEEPSEEK_API_KEY` set to a placeholder and `DEEPSEEK_BASE_URL` pointing at a
loopback listener that accepts and never answers. It requires a describe
answered within three seconds with no `deepseek` descriptor, then a DeepSeek
create refused `provider_unavailable`, and must print `failures=0` and exit 0.
A hub that discovers before reading stdin gives no answer within three seconds
and exits 1.

Started with `--specimens`, the hub answers `{"control":"specimen","id":"s1"}`
as `drafts/provider-stdio.md` specifies: one `specimen.accepted` carrying the
same `id`, the twelve `types` it emits and, in `excluded`, the two grant
answers it serves but withholds, then one envelope of each type in
that order, each from the emitter that sends it in earnest, under the inference
id `specimen-inference`, which holds nothing afterwards. To see it, run

```sh
python3 .claude/skills/verify/scripts/rust-hub-specimens.py "$PWD/rust/target/debug/oap-rust-hub"
```

It starts the hub twice with a throwaway `HOME` and keychain service and no
provider credentials: with `--specimens` it requires the accepted frame, the
twelve specimens in the announced order and an empty sync answer for
`specimen-inference`; without the flag it requires `specimen.error` with
`unsupported`. It must print `failures=0` and exit 0.

Run through `goap validate -provider`, the twelve specimens draw exactly two
diagnostics, and the Rust test pins both: `event_after_terminal`, because one
inference id carries both `inference.completed` and `inference.failed`, and
`schema_invalid` on the `error` specimen, because
`schema/v0.1/provider-envelope.schema.json` defines no `error` envelope
although every tree emits one for a request it cannot address.

oxap answers the same request differently, and the draft decides: its control
frames name the request in `in_reply_to` and a refusal in `reason`, it closes
the run with a `specimen.complete` the draft does not define, and it refuses
specimens while an inference is live, where the Rust hub emits them between
the live inference's frames.

On builds with the secure socket backend the hub answers
`provider.credential.grant.request` for a provider it serves, or one that
awaits a credential at a fixed catalog endpoint, as
`drafts/provider-stdio.md` specifies: a `provider.credential.grant.channel`
naming a fresh owner-only socket, then, once `<nonce>\n<value>` arrives on it,
a `provider.credential.grant.response` with a `credential_ref` and
`expires_at_ms` (`ttl_ms` from the request, five minutes by default). An
`inference.create.request` naming that reference for the same provider sends
the granted key instead of the hub's own, and is refused `credential_expired`
from `expires_at_ms` on. A grant is refused with `accepted: false` for a
provider the hub neither serves nor awaits (`model_not_found`), for a value carried on the
envelope or a nonce already in flight (`invalid_request`), and when no value
arrives within thirty seconds or the channel closes without one
(`credential_rejected`), including a grant still waiting when the connection
ends, which is answered before the hub returns. The hub test

```sh
(cd rust && cargo test -p oxap-serve --test provider grant)
```

runs all of that against real sockets and a loopback provider that records the
`Authorization` header it was sent; all eight tests must pass.

Run the grant exchange against the built executable:

```sh
python3 .claude/skills/verify/scripts/rust-hub-grants.py "$PWD/rust/target/debug/oap-rust-hub"
```

The hub starts with an isolated home, no credentials in its environment and a
loopback provider URL. The caller gets a credential reference from the Unix
socket exchange and uses it to complete an inference. The provider checks the
authorization it received. An unrepresentable expiry is refused with
`invalid_request`. A value with invalid UTF-8 receives `credential_rejected`
with an encoding diagnostic. Closing stdin refuses an outstanding grant with
`credential_rejected` and exits 0. Malformed input also refuses an outstanding
grant and exits 1. A client that stops reading stdout with a pending grant
still sees the hub exit nonzero within the shutdown window. Require the
sockets to be removed and the script to print `failures=0`.

The build probes the socket and owner-only permission APIs used by the grant
backend. On builds without grant channels, the provider descriptor reports
`credential_grant: none` and `grant_kinds: []`. The provider integration
suite checks both fields. Run `rust-hub-specimens.py` with
`--without-grant-channel` against such a binary to check that the specimen
exclusions are empty and a grant request receives a correlated
`unsupported_feature` refusal.

See [Model metadata from the shared cache](rust-hub-model-metadata.md) for the
model and proxy facts the hub publishes. The
[Codex CLI login journey](rust-codex-cli-import.md) verifies credential import.
The [Copilot renewal journey](rust-copilot-inference-renewal.md) verifies
renewal of a stored login during inference.
