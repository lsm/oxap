# Service document in the Rust server

`oxap-rust-hub serve --config F` serves the Agent section of a Decision 0070
service document. The journey starts the real binary with a temporary `HOME`,
a throwaway `OXAP_KEYCHAIN_SERVICE` and `PATH`, and no other environment. It
needs `python3`, no credential and no network beyond loopback. Run from the repository root:

```sh
(cd rust && cargo test -p oxap-serve --test service_config)
(cd rust && cargo test -p oxap-serve --lib service::tests)
```

Require eight passing tests, then one. They must show that:

- every document in `go/validation/testdata/service-invalid.json` exits 1 with
  nothing on stdout and no state written, and a refused value is not printed;
- a part the server cannot serve is reported `unavailable` the same way, and a
  document combined with a binding or history flag exits 2;
- a `.yaml` or `.yml` document is read with the strict subset of
  `zig/src/adapter/service_yaml.zig`: every document in
  `go/validation/testdata/service-valid.json` and `service-invalid.json`,
  written as block YAML with comments, reads as its JSON and gets the same
  schema verdict, a raw stdio YAML document answers `initialize`, anchors,
  tags, merge keys, block scalars, a second document, tab indentation,
  duplicate keys and out-of-range integers are refused with the Zig
  diagnostic, and a missing file is a read error;
- raw stdio, multi-session stdio and HTTP each answer from the document's
  adapters, with `localhost` bound as `127.0.0.1`;
- a multi-session document without `session_history` uses
  `~/.oxap/sessions.jsonl`, and a second server on the same history is refused;
- a type `oxap` entry is refused in an adapter registry, without a `model`, and
  with a model its catalog does not list;
- a served native session works end to end, as
  [rust-served-native-session.md](rust-served-native-session.md) describes.

With a Zig `oxap` and the Rust server built, compare the two on the same YAML
documents; it must print `PASS` with every syntax refusal at the same line and
column:

```sh
python3 .claude/skills/verify/scripts/rust-service-yaml.py zig/zig-out/bin/oxap "$CARGO_TARGET_DIR/debug/oxap-rust-hub"
```
