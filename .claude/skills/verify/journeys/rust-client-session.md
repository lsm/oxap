# Rust client session calls

Use the shared toolchain setup from `SKILL.md`, then run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-client --test session
python3 .claude/skills/verify/scripts/rust-client-session.py --output-dir /tmp/oxap-client-session-<unique>
```

The tests drive `Session::submit`, `cancel`, `state`, `close`, `tools`,
`models`, `resolve_permission` and `resolve_input` on the Rust Hub in process
and against a stub server that sees every request. They cover the route and
envelope each call sends, the `allow_degraded` query, the client participant
answering a resolution, a request naming another session refused before
anything is sent, a reply whose payload names another session or run than its
envelope, a catalog with no capability revision, a resolution of another
interaction, a close answered with anything but 204, a submit sent under the
envelope id its caller chose (`submit_with_envelope_id`), `final_text` reading
only a `run.completed`, and requests going through a caller-built HTTP client
(`with_http_client`).

The script builds `oxap-rust-hub`, the `session` example and `goxap`, starts each
hub with a memory adapter, and runs the example with and without `validate`.
Require exit 0 and the PASS line. The example talks to the hub through a
caller-built `reqwest` client. Each run submits one message (accepted,
`started`, with a run id), reads state, has an unknown run's cancel refused,
cancels the real run, lists tools and models on a third session (each scoped
to it, with the same capability revision), submits there under the envelope id
`req-gates`, resolves the permission and then the input the memory adapter asks
for, prints the run's `final_text` from its event stream, closes a fourth idle
session, and has state and a second close on it refused. `rust.json` and `go.json` must be equal, as must the two
`-validated` files.
