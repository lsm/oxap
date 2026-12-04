# Rust credential grant channel

`oxap_serve::grant::Channel` is the per-grant socket `drafts/provider-stdio.md`
makes tier 1 on the provider stdio binding. `Channel::open` creates a directory
only the owner may traverse (mode `0700`) under the temporary directory, with a
random name, and binds an owner-only (`0600`) unix socket in it. `receive`
consumes the channel, so a settled grant can never accept a second connection:
it accepts one connection, reads `<nonce>\n<value>` to the close, and returns
the value only when the first line is the nonce and the value is non-empty and
at most 64 KiB. Otherwise it names why: `Late` past the deadline, `Cancelled`
when the grant was cancelled, `Rejected` for anything else. Either way the
socket and its directory are gone when it returns, and dropping an unused
channel removes them too.

The provider hub opens one per `provider.credential.grant.request`; see
`rust-inference-serve-hub.md` for the exchange around it.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-serve --test grant_channel)
```

Require all seven tests to pass. Each test opens a real socket, writes to it as a
caller would, and checks what `receive` returns. One test checks both modes and that
the socket and the directory are gone once the channel is dropped, and the
first checks they are gone, and the socket refuses connections, once a grant
has been received.
