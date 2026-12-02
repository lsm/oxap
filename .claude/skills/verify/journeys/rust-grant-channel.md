# Rust credential grant channel

`oxap_serve::grant::Channel` is the per-grant socket `drafts/provider-stdio.md`
makes tier 1 on the provider stdio binding. `Channel::open` creates a directory
only the owner may traverse (mode `0700`) under the temporary directory, with a
random name, and binds a unix socket in it. `receive` accepts one connection and
reads `<nonce>\n<value>` to the close. It returns the value only when the first
line is the nonce and the value is non-empty and at most 64 KiB, and only if it
arrived by the deadline and the grant was not cancelled. Dropping the channel
removes the socket and its directory.

The hub does not use the channel yet: the descriptor still says
`credential_grant: none`, and a grant request is still refused.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-serve --test grant_channel)
```

Require all seven tests to pass. Each test opens a real socket, writes to it as a
caller would, and checks what `receive` returns. One test checks the directory's
mode and that both the socket and the directory are gone once the channel is
dropped.
