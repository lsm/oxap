# Rust auth login

After changing `rust/serve/src/login.rs`, the hub binary's `auth` dispatch or
`AuthStore::save_file`, run on Linux:

```sh
(cd rust && cargo test -p oxap-serve --test auth_login && cargo test -p oxap-auth --test store)
```

The `auth_login` tests run the real `oxap-rust-hub` binary with a cleared
environment and a throwaway `HOME`. With `OXAP_TEST_FIXTURE_PROVIDER=1`,
`auth login --provider test-fixture` must print Zig's text flow (a wrong code
reprompts, `ok` ends in `Login successful.`), print one JSON line per step with
`--json`, and leave `test-fixture` in `$HOME/.oxap/auth.json`, mode `0600` in a
`0700` directory. An unknown provider, or the fixture without the variable,
exits 1 with `auth login failed: UnknownProvider`; input that ends before the
code exits 1 with `auth login cancelled`; neither creates `.oxap`.

The saving tests are compiled out on macOS, where the binary saves through the
login Keychain. Never run the fixture login there by hand; on macOS only the
failure and usage tests run, and they save nothing. The real providers
(`anthropic`, `github-copilot`, `openai-codex`) open a browser or device flow
and are not exercised.
