# Rust credential refresh

After changing `rust/auth/src/refresh.rs`, run its tests and then the script,
which needs `cargo`:

```sh
(cd rust && cargo test -p oxap-auth --lib refresh && cargo test -p oxap-auth --test refresh)
python3 .claude/skills/verify/scripts/rust-credential-refresh.py --output-dir /tmp/oxap-credential-refresh-<unique-name>
```

The script builds a standalone consumer of `oxap-auth` that stores an expired
`openai-codex` login beside an `openai` key in an in-memory keychain, then
refreshes it from six threads at once through one `RefreshLock`, using
`codex::refresh` over a fake token server that answers after 300 ms. It runs
once with a granted reply and once with `invalid_grant`. Nothing contacts a
server, the real keychain or a credential file.

`results.json` must show `pass: true`: the granted run posts the stored refresh
token to the token server once, writes the keychain once, and every thread gets
the renewed login, which is stored with its provider data kept and the `openai`
key untouched; the refused run posts once, every thread gets an error and the
old login stays stored; neither run creates `.oxap` in its throwaway `HOME`.
The single post is evidence, not proof, that the threads waited: the
deterministic ordering is pinned by the unit tests in `refresh.rs`.
