# Copilot model discovery from a stored login

On Linux, build the Rust hub using the [provider hub journey](rust-inference-serve-hub.md).
Set `rust_hub` to the path of the built executable and run from the repository root:

```sh
python3 .claude/skills/verify/scripts/rust-copilot-stored-models.py \
  "$rust_hub" --output-dir "$EVIDENCE/copilot-stored-models"
```

Require exit 0 and `passed=8/8`. The script invokes the released-style hub
command with a throwaway home, a synthetic login and two loopback endpoints.
Check `results.json` for these outcomes:

- The stored enterprise login publishes its chat models and limits. Inference
  uses its declared chat endpoint even when a different global endpoint is set.
- A legacy public login uses the public Copilot endpoint. A login with no saved
  model IDs uses the built-in list. No models appear when signed out or when an
  enterprise login lacks a usable chat endpoint.
- A login that changes origin after the first chat request cannot provide a
  replacement token for the old origin. The caller sees `credential_rejected`.
  A redirect response sends no inference to the other endpoint.

Compare the Zig persisted-list, enterprise fallback and signed-out cases in
`zig/src/model_catalog.zig` and the stored OAuth origin cases in
`zig/src/protocol/oxap/provider/server.zig`. The Rust journey exercises discovery
from login data. The live GitHub model catalog and macOS Keychain are outside
this journey.
