# Rust client open

Use the shared toolchain setup from `SKILL.md`, then run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-client --test open --test validation
python3 .claude/skills/verify/scripts/rust-client-open.py --output-dir /tmp/oxap-client-open-<unique>
```

The tests open sessions on the Rust Hub in process and against a stub server
that sees every request. They cover a named and a minted session, a fresh
`client-<prefix>-<n>` id per request, the capability revision cited when tool
sources are attached, and a refusal for a response or an `error.response` that
cites another request id or another session, and for an open payload naming a
session its envelope does not. The `validation` tests check that
`with_envelope_validation` refuses a success or `error.response` envelope the
schema rejects, on every call, while a plain client accepts the same bytes.

The script builds `oxap-rust-hub`, the `open` example and `goxap`, starts each
hub with a memory adapter, and runs the example against it. Require exit 0, the
PASS line, and for both hubs `opened s-client memory`, `minted true memory`,
`duplicate 409 session_exists` and `unknown 404 unknown_adapter`. `rust.json`
and `go.json` hold the example's lines beside a reference built from plain HTTP
posts; they must be equal. The script then reruns the example with `validate`
on session `s-validated`; `rust-validated.json` and `go-validated.json` must
match too, proving every real response from both hubs passes the schema.
