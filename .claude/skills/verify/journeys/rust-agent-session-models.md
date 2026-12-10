# Rust agent session model list and model at open

A native Rust agent session lists the catalog its adapter was built with and
runs on the model its open names. This journey drives the adapter through its
contract with a scripted loop that records the model each turn was sent to and
the fixed key it carried; `rust-served-native-session.md` covers the served
catalog. It needs no credential and no network.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-adapter-oxap --test session models::)
```

Require eight passing tests. They must show that:

- the probe advertises `models.list` as degraded, a list that does not opt in is
  refused with that feature, one naming another session is refused, and a
  closed session refuses it with `SessionClosed`;
- the list carries every catalog model by its `provider/api@id` reference, with
  its display name, provider and context window, and only the session's model is
  the default;
- `Config::model` is listed first, as the one default, when the catalog is empty
  or omits it, and an open may name it then;
- an open whose `oxap` metadata names a model by reference, or by its provider
  wire such as `local/openai-chat-completions@m`, runs on it: the session state,
  the list's current model, the submit's `model_id` and the model the loop's
  turn is sent to all name it;
- an open naming a model outside the catalog, by id, provider or wire, is refused
  with `ModelNotFound`, and an empty name keeps the adapter's own model;
- a fixed `Config::api_key` reaches turns on `Config::model`'s provider and not a
  session opened on another provider's model.

To see these bite, replace `Some(wanted) => chosen(&self.catalog(), wanted)?,`
in `open` in `rust/adapter/oxap/src/adapter.rs` with
`Some(_) => self.agent.model.clone(),`: the open, wire, refusal and key tests
must fail. Restore the file afterwards.
