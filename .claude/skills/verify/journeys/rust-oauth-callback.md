# Rust OAuth PKCE and callback

After changing `Pkce` or `CallbackListener` in `rust/auth`, run its tests and
then the script, which needs `cargo` and `curl`:

```sh
(cd rust && cargo test -p oxap-auth --test pkce --test callback)
python3 .claude/skills/verify/scripts/rust-oauth-callback.py --output-dir /tmp/oxap-oauth-callback-<unique-name>
```

The script builds a standalone consumer of `oxap-auth` that generates a PKCE
pair, opens the loopback listener and waits for the callback, and uses `curl`
as the browser: a callback with a forged state, a request for another path,
then the genuine callback with a percent-encoded code. A second run waits
300 ms with no callback. Nothing contacts an OAuth provider or a keychain.

`results.json` must show `pass: true`: the redirect is
`http://localhost:<port>/callback`, the verifier has 43 characters and the
challenge equals the S256 digest Python computes from it, curl sees `400`,
`404` and `200` with a page saying `Signed in.`, the consumer prints
`code abc/123`, and the idle run prints `timed-out`.
