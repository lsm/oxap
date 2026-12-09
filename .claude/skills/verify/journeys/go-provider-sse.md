# Go provider SSE progress and settlement

With the shared verification setup and mutex, run from the repository root:

```sh
env -i PATH="$PATH" HOME="$EVIDENCE" NODE_ENV=test \
  GOCACHE="$(go env GOCACHE)" GOPATH="$(go env GOPATH)" \
  go run go/internal/inferenceserve/testdata/sse-smoke.go \
  > "$EVIDENCE/go-provider-sse.log" 2>&1
```

Require exit 0 and `passed=6/6`. The Go inference runner sends HTTP requests
to an anonymous loopback peer and emits provider-profile envelopes. Both
wires must deliver the text delta and complete once. OpenAI must deliver the
open call's argument deltas around the late arguments for a closed call, then
fail once without applying the next frame. Anthropic must deliver the text
before an error in the unterminated last frame and fail once with its message.
An OpenAI model with an empty base URL and a peer that disconnects before
responding must each produce one sequence-1 `provider_unavailable` failure
after acceptance, with the request error in its message. The disconnect case
must reach the peer with one POST.
The transcript records the observed envelopes. The Go runner is exercised
directly because `goxap` has no provider CLI binding.
