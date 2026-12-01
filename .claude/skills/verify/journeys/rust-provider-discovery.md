# Rust model discoverer

`oxap-provider` probes each catalog row's models endpoint and assembles the
model list with `Discoverer::discover`, ported from `Discoverer` in
`go/internal/provider/discovery.go`. This slice probes the catalog's own
endpoints on every call; the listing cache and base-URL overrides are separate
slices.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test discovery)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `discovery` test serves every row from a loopback server and must show that:

- a row with no environment or stored credential is never probed, and one
  stored credential under a shared group lists every row in the group;
- an anthropic-messages listing carries `x-api-key` and `anthropic-version`,
  any other wire carries a bearer `authorization`, and both go to the row's
  models path;
- a 401 or 403 names the row key-refused, a coding plan is then dropped and a
  pay-as-you-go row falls back to its declared models, and a 402 drops a plan
  without naming it key-refused;
- coding plans are listed before pay-as-you-go rows;
- an outage falls back to the declared models with the row's figures;
- a region variable moves the probe to that region's endpoint;
- Command Code keeps only models that support chat completions.

No real provider is contacted.
