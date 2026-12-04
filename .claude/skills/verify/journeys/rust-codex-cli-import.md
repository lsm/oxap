# Rust provider hub recognizes a Codex CLI login

Build the Rust hub and run the CLI journey against that binary:

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-serve --bin oxap-rust-hub
python3 .claude/skills/verify/scripts/rust-codex-cli-import.py rust/target/debug/oxap-rust-hub
```

The script sends an inference request to the provider hub with an isolated
home, a separate keychain identity, synthetic login files, and no provider
keys in the environment. Require one correlated reply and exit 0 per case.
The hub recognizes a login from the default directory and from `CODEX_HOME`.
An empty or malformed override leaves the credential missing. Require
`passed=4/4 persisted=False` and `secrets=False` on every reply.

The hub reports `provider_unavailable` when it recognizes the credential.
Codex Responses inference is a separate wire port. The Rust auth tests use a
fake keychain to cover lookup through a symlinked `CODEX_HOME`, expiry, and
the precedence of a login saved by oxap. Zig's `test-unit-utils` group checks
that a symlink and its target produce the same Codex Keychain account.
