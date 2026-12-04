# Codex Responses over Rust provider stdio

From the repository root on Linux with the Verify lock held, run:

```sh
python3 .claude/skills/verify/scripts/rust-azure-wire.py --codex --output-dir "$EVIDENCE/codex-wire"
```

Require `passed=12/12` and exit 0. The fixture supplies a configured model and a
synthetic expired login to the real Rust provider stdio endpoint. The endpoint must
describe and list it under `openai-responses`, send one Codex Responses request
with the renewed bearer, account header, and CLI version, and stream text. It
must refuse an explicit output cap with `unsupported_feature` before sending it.
A model at an address outside the login's configured origin fails with
`credential_missing` and sends no upstream request. A public model reference
with a grant must stream before discovery and send the version without the
stored account header. When the peer rejects a still-current token with HTTP
401 or 403, the endpoint must retry once with the replacement bearer and account
header and complete the inference. An expired login imported from the CLI must
settle as `credential_expired`, send no inference, and create no local credential
store. `results.json` records the frames and loopback observations.

The Linux `Rust SDK` CI job runs this journey and the Azure control against the
pull request's merge tree.
