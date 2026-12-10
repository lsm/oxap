# Rust agent session model list and model at open

A native Rust agent session lists the catalog its adapter was built with and
runs on the model its open names. No endpoint serves the adapter yet, so this
journey drives it through the adapter contract with a scripted loop that
records the model each turn was sent to. It needs no credential and no network.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-adapter-oxap --test session models::)
```

Require four passing tests. They must show that:

- the probe advertises `models.list` as degraded, a list that does not opt in is
  refused with that feature, and one naming another session is refused;
- the list carries every catalog model by its `provider/api@id` reference, with
  its display name, provider and context window, and only the session's model is
  the default;
- an open whose `oxap` metadata names a model by reference, or by its provider
  wire such as `local/openai-chat-completions@m`, runs on it: the session state,
  the list's current model, the submit's `model_id` and the model the loop's
  turn is sent to all name it;
- an open naming a model outside the catalog, by id, provider or wire, is refused
  with `ModelNotFound`, and an empty name keeps the adapter's own model.

To see these bite, replace `Some(wanted) => chosen(&self.models, wanted)?,` in
`open` in `rust/adapter/oxap/src/adapter.rs` with
`Some(_) => self.agent.model.clone(),`: the open, wire and refusal tests must
fail. Restore the file afterwards.
