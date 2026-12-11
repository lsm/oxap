# Native Rust oxap session: steering and a run's tool choice

`oxap-rust-hub serve --config F` serves a type `oxap` entry with the native Rust
agent loop. This journey builds the hub, starts it on multi-session stdio with a
temporary `HOME` and a throwaway `OXAP_KEYCHAIN_SERVICE`, and plays the
OpenAI-compatible model from a loopback HTTP peer. It needs Python 3.11 or newer,
no credential and no network beyond loopback.

```sh
(cd rust && cargo build -p oxap-serve --bin oxap-rust-hub)
python3 .claude/skills/verify/scripts/rust-native-steer-tool-selection.py \
  --binary "${CARGO_TARGET_DIR:-rust/target}/debug/oxap-rust-hub" \
  --output-dir "$EVIDENCE/rust-native-steer-tool-selection"
```

Require `PASS hub exit 0`. Read `evidence.json` and confirm:

- a `tool_choice` that is not the typed policy (both `allowed` and
  `disallowed`) is refused as `unsatisfiable` for `run.tool_selection`;
- a steer with no running run is refused with `no_active_run`;
- the run that allowed only `Read` offered the model only `Read` in both of its
  requests, and its call to `Write` ended `action.call.failed` with
  `refused_by_policy`;
- a steer to a running run is admitted as `steered`, the run reports one
  `run.steer.applied` at the `turn` boundary before `run.completed`, the next
  model request carries the guidance, and that run offers every tool again.

`events.json` and `provider-requests.json` keep the hub's events and each
request the model received.
