# Rust Codex login

After changing `rust/auth/src/codex.rs` or the shared token exchange in
`rust/auth/src/oauth.rs`, run the tests and then the script, which needs
`cargo` and `curl`:

```sh
(cd rust && cargo test -p oxap-auth --test codex)
python3 .claude/skills/verify/scripts/rust-codex-login.py --output-dir /tmp/oxap-codex-login-<unique-name>
```

The script builds a standalone consumer of `oxap-auth` whose token transport is
a fake that prints each post and answers with a canned reply, so nothing
contacts OpenAI or a keychain. It runs the browser login with `curl` following
the shown authorize URL's redirect back to the listener, a refresh whose reply
rotates neither the refresh token nor the account, a refresh the fake
refuses with HTTP 400 and `invalid_grant`, a device-code login whose fake
answers two polls as pending before granting, and a combined login that offers
both while the device code stays pending and `curl` returns through the browser.

`results.json` must show `pass: true`: the authorize URL is the Codex one with
a `http://localhost:<port>/auth/callback` redirect; the code exchange is a
form repeating that redirect with the code curl delivered and a verifier that
hashes to the URL's S256 challenge; the login keeps the reply's account as
provider data; the refresh posts JSON and keeps the old refresh token and
account; every token exchange goes to the Codex token URL; the refusal names only
the OAuth error code; and the device login shows its code with the Codex
device page, polls three times with the device id and code, and exchanges the
grant as a form with the device-auth redirect, keeping the account; the
combined login shows the authorize URL with instructions naming the device
page and code, and exchanges the browser's code with the localhost redirect.
