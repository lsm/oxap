# Rust custom providers from the home provider file

The Rust server reads `~/.oxap/providers.json` as Zig's
`zig/src/custom_providers.zig` does and serves each declared provider's models.
The end-to-end test starts the real `oxap-rust-hub serve --config` against a
loopback fake provider; it needs no credential and no network. Adding and
deleting a provider are library functions in `oxap_provider::custom`; the Rust
tree has no `/provider` command, so the served test edits the file through
them.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test custom)
(cd rust && cargo test -p oxap-serve --test service_config custom_provider)
(cd rust && cargo test -p oxap-serve --test service_config file_editor)
(cd rust && cargo test -p oxap-serve --test service_config overrid)
(cd rust && cargo test -p oxap-inference-serve --test send overridden_address)
```

Require twenty passing tests. They must show that:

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
- every refusal Zig makes of an `overrides` row is made: a member outside
  `base_url`, `carries_version`, `forwards_credential`, `headers`, `id` and
  `models`, a wrong-typed member, an id the catalog lacks, `github-copilot`, a
  duplicate, and the base URL and header refusals providers get;
- an override moves the row to its address and adds its headers, lists through
  `/v1/models` when the catalogued address carried `/v1`, and the row then gets
  no stored key unless it says `forwards_credential: true`; an address on the
  catalogued origin, an address it does not move, or an `OXAP_BASE_URL` naming
  another keeps the stored key;
- a served `openrouter` override listing through the fake provider lists only
  the model it names, under its name, and neither the listing nor the turn
  carries the stored key from `auth.json`, so the turn fails without a request;
  with `forwards_credential: true` the turn reaches the new address with the
  stored key and the override's header; when the listing answers nothing
  usable, the override's named models are offered and a turn runs on one.
- a `deepseek` override lists and runs on the completions wire at its address;
  an `openai-codex` override lists the models it names;
- a stored `anthropic` login reaches an overridden address only when the
  override says `forwards_credential: true`, and is otherwise refused before
  any request;
- adding a provider writes it after the rows the file already holds, keeping
  its overrides, and refuses with the loader's reason what the loader would
  refuse, leaving the file as it was; deleting drops only that provider's row
  and refuses an id the file does not declare; both refuse without a `HOME` and
  leave the file readable only by its owner (0600), as Zig writes it;
- a served session on a file where one provider was added and another deleted
  lists and runs only the one kept.

To see editing bite, make `delete_provider` skip its `replace`: the served
file-editor test must list the deleted provider's models.

To see discovery bite, make `custom_listing` in
`rust/provider/src/discovery.rs` return `None`: the listing test must fail.

To see withholding bite, set `row.withholds_stored` to `false` in `apply` in
`rust/provider/src/custom.rs`: the unit and the served withholding tests must
fail. To see the allowlist bite, return early from `narrow`: the served
listing must name `other` too.

To see these bite, delete the `for custom in oxap_provider::custom::load(...)`
loop from `runner` in `rust/serve/src/provider.rs`: the served test must fail
with the model refused at open. Restore the file afterwards.
