# Rust provider stream events

`oxap-provider`'s `Event` is what a provider stream emits, ported from
`go/internal/provider/events.go`. Go's flat `Event` struct becomes one enum
variant per kind, each holding only the fields Go's streams set for that kind.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test events)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The test must show all thirteen kinds reporting Go's `EventKind` spellings in
order, `start` through `keepalive`.

No stream produces these events yet, so emission order and partial-message
contents are unverified until the stream slice lands.
