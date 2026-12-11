# Rust custom providers from the home provider file

The Rust server reads `~/.oxap/providers.json` as Zig's
`zig/src/custom_providers.zig` does and serves each declared provider's models.
The end-to-end test starts the real `oxap-rust-hub serve --config` against a
loopback fake provider; it needs no credential and no network. The `overrides`
array's rows, and adding or deleting a provider from the command line, are not
ported yet.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test custom)
(cd rust && cargo test -p oxap-serve --test service_config custom_provider)
```

Require six passing tests. They must show that:

- every refusal Zig's loader makes is made, with the same reason, and refuses
  the whole file: a missing or malformed id, a catalogued id or credential
  group, a duplicate, a missing or unparsable base URL or one
  carrying a user, password, query or fragment, an api outside
  `openai-completions`, `openai-responses` and `anthropic-messages`, an auth
  that is neither `"none"` nor `{"env": name}`, a header that is neither a
  string nor `{"env": name}` or whose variable is unset, a model without an id;
- a declared model keeps its name and limits, falls back to the provider's and
  then to 128000 and 32768, drops a trailing `/v1` unless `carries_version` is
  true, and carries `auth: "none"`, `reasoning` and `capabilities`;
- a served native session opened on `gateway/openai-completions@local` lists
  that model under its declared name and runs a turn that reaches
  `POST /v1/chat/completions` with the key from the declared variable and the
  header resolved from the environment, and no envelope carries the key;
- an `auth: "none"` provider that declares its own `Authorization` header sends
  that header and no empty bearer beside it.
- a served provider declaring no models lists every model its `GET /v1/models`
  answers, and that request carries the declared key and header; one declaring
  models lists only those of the answer, keeping the declared name and limits
  and filling the limits it leaves unset from the answer, then the provider,
  then 128000 and 32768.

To see discovery bite, make `custom_listing` in
`rust/provider/src/discovery.rs` return `None`: the listing test must fail.

To see these bite, delete the `for custom in oxap_provider::custom::load(...)`
loop from `runner` in `rust/serve/src/provider.rs`: the served test must fail
with the model refused at open. Restore the file afterwards.
