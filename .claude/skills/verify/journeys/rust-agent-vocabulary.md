# Rust agent vocabulary

`oxap-agent` is the native Rust agent loop. Its first layer is the loop's
vocabulary ported from `go/internal/agent`: the events a run emits
(`event.go`), what a finished turn means for the run (`outcome.go`), and how a
provider failure is classified for retry (`classify.go`).

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-agent)
(cd rust && cargo clippy -p oxap-agent --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `vocabulary` test must pass and show that every event renders the Go
event kind and only `agent_end` and `run_failed` are terminal; that a reply
runs its tool calls whatever stop reason it reports, except an errored,
aborted or filtered one, and a cut-off call stops being retried after three in
a row; and that every reason in Go's classification table lands in the same
class, with only transient and throttled failures retryable.

This layer runs nothing. The loop itself, streaming a turn, tool resolution,
cancellation, compaction and retries are unverified until their own journeys
land.
