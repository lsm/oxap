# Read plan windows, spend and balances in Go

Run from the repository root with the Verify mutex and an isolated temporary
directory. The consumer replays the same four recordings as Zig through the
Go runner's HTTP transport. It makes no live requests.

```sh
env -i PATH="$PATH" HOME="$TMPDIR" TMPDIR="$TMPDIR" NODE_ENV=test \
  GOCACHE="$(go env GOCACHE)" GOPATH="$(go env GOPATH)" \
  go run go/internal/inferenceserve/testdata/usage-decoders/main.go
```

Expect exit 0, 12 readings and 11 requests.

- MiniMax reports 8% and 19%. At 59,999 ms the cache serves both windows.
  A refusal at 60,000 ms keeps both stale with their original timestamps.
  An account without a plan reads `ok` with no windows.
- OpenRouter reports 25.5 USD spent and 74.5 left. A different key has
  unlimited spend with 0.00000025 used. A daily limit uses the daily amount.
- DeepSeek preserves 110.00 CNY. Duplicate currencies fail.
- Z.AI uses bare authorization. Its monthly tool quota is exhausted, with
  weekly and five-hour windows at 25% and 42%. A token limit without a
  period defaults to five hours. Duplicate windows fail.
