# Rust GitHub Copilot login

After changing `rust/auth/src/copilot.rs`, run the tests and then the script,
which needs `cargo`:

```sh
(cd rust && cargo test -p oxap-auth --test copilot)
python3 .claude/skills/verify/scripts/rust-copilot-login.py --output-dir /tmp/oxap-copilot-login-<unique-name>
```

The script builds a standalone consumer of `oxap-auth` whose transport is a
fake GitHub that prints each post and get and answers with canned replies, so
nothing contacts GitHub or a keychain. It runs a github.com device login whose
fake answers two polls as pending before granting, an enterprise device login
whose Copilot token comes back as a bare quoted string, and a refresh of an
enterprise credential.

`results.json` must show `pass: true`: the github.com login asks for a device
code as a JSON-accepting form with the Copilot client id, shows the code with GitHub's device
page, polls three times with the device-code grant, trades the GitHub token for
a Copilot token at `api.github.com` with a bearer header, and records the
`baseUrl` the token's `proxy-ep` names; the enterprise login sends every
request to its own domain, records it as `enterpriseUrl` and falls back to the
default base URL; the refresh asks only the recorded enterprise domain and
keeps the GitHub token and provider data. Expiry is five minutes before the
reply's `expires_at`, or before the token's own `exp` when the reply is a bare
token, as in the enterprise case.
