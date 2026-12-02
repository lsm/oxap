# Rust provider conversation id

`conversation_id` in `oxap-provider` names the conversation a request belongs
to, for the session header a catalogued endpoint asks for. It is ported from
`conversationId` in `zig/src/provider_catalog.zig`: a given session id wins,
and otherwise the id is a hash of the system prompt and the first user
message, so every later turn of one conversation keeps the same id.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test conversation)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `conversation` test must pass and show that:

- a given session id is returned as is;
- a later turn, with assistant replies and further user messages, keeps the
  first turn's id, and that id is pinned, so it stays stable across builds;
- a different first message, the same text split into parts, a different
  image, or a different system prompt gives a different id.

Divergence from Zig: Zig hashes with Wyhash and prefixes `oapx-`; Rust uses
64-bit FNV-1a, which needs no dependency and is fixed by definition, and
prefixes `oxap-`. The id only has to be stable within one runtime, so the two
trees need not agree on its value.
