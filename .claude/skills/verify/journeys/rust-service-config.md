# Service document in the Rust server

`oxap-rust-hub serve --config F` serves the Agent section of a Decision 0070
service document. The journey starts the real binary with a temporary `HOME`,
a throwaway `OXAP_KEYCHAIN_SERVICE` and `PATH`, and no other environment. It
needs `python3`, no credential and no network beyond loopback. Run from the repository root:

```sh
(cd rust && cargo test -p oxap-serve --test service_config)
```

Require six passing tests. They must show that:

- every document in `go/validation/testdata/service-invalid.json` exits 1 with
  nothing on stdout and no state written, and a refused value is not printed;
- a part the server cannot serve is reported `unavailable` the same way, and a
  document combined with a binding or history flag exits 2;
- a YAML document is `unavailable`, and a missing file is a read error whatever
  its extension;
- raw stdio, multi-session stdio and HTTP each answer from the document's
  adapters, with `localhost` bound as `127.0.0.1`;
- a multi-session document without `session_history` uses
  `~/.oxap/sessions.jsonl`, and a second server on the same history is refused;
- a type `oxap` entry is refused in an adapter registry, without a `model`, and
  with a model its catalog does not list;
- a served native session works end to end, as
  [rust-served-native-session.md](rust-served-native-session.md) describes.
