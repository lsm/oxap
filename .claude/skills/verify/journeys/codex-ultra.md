# Codex ultra reasoning

Follow the shared Verify setup. Run from the repository root with a fresh
evidence directory on the build host.

```sh
zig build --build-file zig/build.zig install -Doptimize=ReleaseSafe --prefix "$EVIDENCE/oxap"
python3 .claude/skills/verify/scripts/codex-ultra.py "$EVIDENCE/oxap/bin/oxap"
for fixture in valid/session-settings-at-open valid/session-settings-live-update-level-only schema-invalid/session-settings-unknown-level; do
  "$EVIDENCE/oxap/bin/oxap" validate "fixtures/$fixture.json"
  printf '%s exit=%s\n' "$fixture" "$?"
done
```

The stdio hub must accept and report `ultra` at open and on a live update.
The synthetic app-server records `ultra` in the thread start config and in
the first turn after the update. Both operations must still reject
`persistent` with `schema_invalid`. Expect three native calls and a clean hub
exit. Zig CI runs the same journey without authentication or provider calls.

Both valid traces must exit 0. The unknown-level trace must exit nonzero
with `schema_invalid`.

The SDK wire fixtures in CI must carry `ultra` from public run options into
`session.open.request` and preserve `ultra` received in model metadata. Run
the focused SDK consumers on the build host:

```sh
go test ./go/sdk -run '^TestOXAPCombinedFakeHost$'
npm run build:sdk
node --test dist/test/oxap_client.test.js dist/test/model_facts.test.js
PYTHONPATH=sdk/python/src python3 sdk/python/tests/test_oxap_wire.py OxapWireTests.test_combined_profile_models_provider_and_agent
cargo test --locked --manifest-path rust/Cargo.toml -p oxap-sdk --test oxap_client
```

Use an isolated test environment with no provider credentials. The SDK
fixtures echo the chosen level or publish it in catalog metadata. The Rust
fixture also checks that `max` survives catalog decoding and session open.
