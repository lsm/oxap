# Read response limits in the Go runner

From the repository root under the Verify mutex, use a fresh temporary home.
The HTTP transport replays Anthropic Messages (429), OpenAI Chat Completions
(200) and OpenRouter (200). No provider or credential store is contacted.

```sh
env -i PATH="$PATH" HOME="$TMPDIR" TMPDIR="$TMPDIR" NODE_ENV=test \
  GOCACHE="$(go env GOCACHE)" GOPATH="$(go env GOPATH)" \
  go run go/internal/inferenceserve/testdata/header-usage/main.go
```

Expect exit 0, eight clock readings, three inferences and two endpoint reads.
A second credential sees no meters. The exhausted Anthropic requests meter
expires at 5,000 ms and its two token meters at 60,000 ms. An invalid reset
uses the same fallback as a missing one. OpenAI requests expire at 1,500 ms
and tokens at 62,000 ms. OpenRouter shows spend before both header meters.
At 60,000 ms a failed refresh marks spend and tokens stale. Only spend
remains at 62,000 ms.
