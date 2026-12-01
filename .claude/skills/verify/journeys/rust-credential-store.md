# Rust credential store

After changing `rust/auth`, run its tests and then, with `oxap` rebuilt in
ReleaseSafe:

```sh
(cd rust && cargo test -p oxap-auth)
python3 .claude/skills/verify/scripts/rust-credential-store.py --output-dir /tmp/oap-credential-store-<unique-name>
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
