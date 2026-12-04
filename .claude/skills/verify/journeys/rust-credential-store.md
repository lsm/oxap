# Rust credential store

After changing `rust/auth`, run its tests and then, with `oxap` rebuilt in
ReleaseSafe:

```sh
(cd rust && cargo test -p oxap-auth)
python3 .claude/skills/verify/scripts/rust-credential-store.py --output-dir /tmp/oxap-credential-store-<unique-name>
```

The script builds a standalone Rust consumer of `oxap-auth` that writes an
expired OAuth entry for `anthropic` and an API key for `openai` into a
throwaway `HOME`, then a standalone Go SDK consumer that asks the real `oxap`
for its auth providers, once with an empty throwaway `HOME` and once with the
written one. Both runs set a fresh `OXAP_KEYCHAIN_SERVICE` and `CODEX_HOME`
inside the throwaway `HOME`, pass no provider variable, and the service is
deleted on every exit.

`results.json` must show `pass: true`: the Rust store reads back what it wrote,
both from the file and through `AuthStore::load_default` with a keychain that
reports itself unavailable, which must fall back to the same file; both providers are `login_required` in the empty home, and in the written home
`anthropic` is `expired`, `openai` is `authenticated` and every other provider
is unchanged. The values are synthetic; nothing calls a provider.

After changing the macOS Keychain backend (`SystemKeychain`) or
`AuthStore::save_provider`, add `--keychain`
and run on a Mac where the login keychain is unlocked. An SSH session cannot
reach it (writes fail with `errSecAuthFailed`), so on a remote Mac start the
script from the logged-in user's GUI session, for example a `.command` file
opened with `open -a Terminal`. The Rust consumer then also writes the
`anthropic` entry through `SystemKeychain` into the throwaway service, with no
file in a third home, saves the `openai` key beside it with
`AuthStore::save_provider`, and reads both back through `AuthStore::load_default`:
`keychain_round_trip` is `true`. `keychain_home` must equal the empty home's
statuses, and the run must not stop at a prompt: an unsigned item's access list
names only the binary that wrote it, so `oxap`, reading with interaction
refused, falls back to the absent file instead of asking. A shared signed
identity is what lets both read one item. The gated integration tests use the same session:

```sh
(cd rust && OXAP_RUST_KEYCHAIN_INTEGRATION=1 cargo test -p oxap-auth --test system_keychain)
```

They name their service for the run and delete both accounts on every exit.
