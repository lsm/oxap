# Rust inference-serve runner create

`oxap-inference-serve`'s `Runner::create` decides an `inference.create` as
`go/internal/inferenceserve/runner.go`'s `Runner.Create` does before it sends:
an unscoped refusal for a create it cannot serve, or an accepted response then
`inference.failed` for an unlisted model, a missing credential or a missing
provider header. A create that passes returns a `Launch` carrying the model,
credential key, catalog headers and both wires' options.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-inference-serve --test runner --test grants)
(cd rust && cargo clippy -p oxap-inference-serve --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
go test ./go/internal/inferenceserve -run 'Refused|DoesNotServe|NoCredential|CredentialRef|UnlistedModel|StoredCredential|BlocksFromAnonymous'
```

Both suites must pass. The Rust test must show five unservable refs refused with
no inference id; an unserved provider refused `credential_missing`,
`credential_rejected`, `provider_unavailable` or `model_not_found` by its
catalog row and credential; an unlisted model failing `model_not_found` before
any credential is looked for; deepseek still needing a key when its model
allows anonymous use; a stored key launching as an environment one does; a
missing header failing `invalid_request`; and both wires launching with the
requested token cap, temperature and tool choice.

A `credential_ref` the runner's `grants` bound for the same provider launches
with the granted key in place of the host's own. From its expiry on, it is
refused `credential_expired`, and stays refused even if the clock reads earlier
again, because the key is dropped. Any lookup at or after a grant's expiry
drops that grant's key, whichever reference the lookup names
(`--test grants`). A reference bound for another
provider names no credential and is refused `credential_missing`. A live grant
also reaches a provider that awaits a credential and has a fixed endpoint
though it lists no models: the create is accepted and launches the model the
catalog row resolves on the wire the model ref names, with the row's limits and
the granted key, while the same create with no grant is still refused
`credential_missing`. An expired grant is refused `credential_expired` before
any other check, even for a provider with no fixed endpoint. Go has no
grant store, so only the Rust test covers this.

Sending the request and streaming the reply are covered by
`rust-inference-serve-send.md`.
