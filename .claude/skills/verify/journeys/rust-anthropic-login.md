# Rust Anthropic login

After changing `rust/auth/src/anthropic.rs` or the shared token exchange in
`rust/auth/src/oauth.rs`, run the tests and then the script, which needs
`cargo` and `curl`:

```sh
(cd rust && cargo test -p oxap-auth --test anthropic)
python3 .claude/skills/verify/scripts/rust-anthropic-login.py --output-dir /tmp/oxap-anthropic-login-<unique-name>
```

The script builds a standalone consumer of `oxap-auth` whose token transport is
a fake that prints each post and answers with a canned reply, so nothing
contacts Anthropic or a keychain. It runs three logins: the loopback login with
`curl` following the shown authorize URL's redirect back to the listener, the
pasted login fed a pasted callback URL on stdin, and a refresh the fake
refuses with HTTP 400 and `invalid_grant`, as RFC 6749 section 5.2 specifies.

`results.json` must show `pass: true`: the loopback redirect is
`http://localhost:<port>/callback` and the exchange repeats that redirect and
the URL's state with the code curl delivered; the pasted login keeps the
console redirect and exchanges the pasted code and state; both verifiers hash
to the URL's S256 challenge; every post goes to the console token URL; and the
refusal names only the OAuth error code, never the reply's description.
