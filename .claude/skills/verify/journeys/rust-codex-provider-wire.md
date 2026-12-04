# Codex Responses over Rust provider stdio

From the repository root on Linux with the Verify lock held, run:

```sh
python3 .claude/skills/verify/scripts/rust-azure-wire.py --codex --output-dir "$EVIDENCE/codex-wire"
```

Require `passed=7/7` and exit 0. The fixture supplies a configured model and a
synthetic expired login to the real Rust provider stdio endpoint. The endpoint must
describe and list it under `openai-responses`, send one Codex Responses request
with the renewed bearer and account header, and finish with streamed text. It
must refuse an explicit output cap with `unsupported_feature` before sending it.
A model at an address outside the login's configured origin fails with
`credential_missing` and sends no upstream request. `results.json` records
the frames and loopback observations. This journey covers the configured-model
send path.

The Linux `Rust SDK` CI job runs this journey and the Azure control against the
pull request's merge tree.
