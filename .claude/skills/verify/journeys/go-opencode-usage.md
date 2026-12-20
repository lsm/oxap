# Read OpenCode Go windows from the Go inference runner

From the repository root under the Verify mutex, run the same consumer as CI.
Its HTTP transport replays the recorded OpenCode Go response. It never contacts
a provider or opens a credential store.

```sh
env -i PATH="$PATH" HOME="$TMPDIR" TMPDIR="$TMPDIR" NODE_ENV=test \
  GOCACHE="$(go env GOCACHE)" GOPATH="$(go env GOPATH)" \
  go run go/internal/inferenceserve/testdata/usage/main.go
```

Expect exit 0, ten readings, five requests and three recovered windows.
Missing credentials and a different origin make no request. The five-hour,
weekly and monthly percentages are 30, 100 and 50. The weekly window is
exhausted. A caller edit cannot change the cached result. Rotating the key
gets a redirect error with no windows. At one minute an invalid calendar
date leaves the first key's observations stale with their original time.
The next minute restores fresh readings. A second provider using the same
key gets its own error without changing the first provider’s windows.
