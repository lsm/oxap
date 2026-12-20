# Read MiniMax, OpenRouter, DeepSeek and Z.AI usage

Run under the verify lock with a fresh evidence directory. The probe replays
one response per row through the same snapshot as OpenCode Go
(`opencode-go-usage.md`). Only the HTTP fetch and monotonic clock are
simulated; no credential or network is used.

The bodies in `scripts/` are the vendors' published examples for
[MiniMax](https://platform.minimax.io/docs/m-plan/usage-rules.md),
[OpenRouter](https://openrouter.ai/docs/api/api-reference/api-keys/get-current-key)
(trimmed) and [DeepSeek](https://api-docs.deepseek.com/api/get-user-balance).
Z.AI publishes no example, so `zai-usage.json` is synthetic. Its type, percent
and count members are those its own
[usage plugin](https://github.com/zai-org/zai-coding-plugins/blob/0446d0bb0bc537d97d3ab3664c4b8b9c4a0e1254/plugins/glm-plan-usage/skills/usage-query-skill/scripts/query-usage.mjs)
reads. `CREDIT_LIMIT`, the `unit` and `number` pair and `nextResetTime` come
from [yapcap](https://github.com/TopiCsarno/yapcap/blob/e65937c985941805c65d8f97e473f810b191e830/fixtures/zai/README.md)
and [CodexBar](https://github.com/steipete/CodexBar/blob/1a9a8cba8b445d351b10a263bbe7317e8b0cd486/docs/zai.md),
two clients of the same endpoint. Check it against a live account before
calling that row first-class. Inline bodies cover a Z.AI limit without a
duration and an OpenRouter key without a cap. A third is MiniMax's live answer
for an account without a plan: a successful `base_resp` and no `model_remains`.

```sh
zig build --build-file zig/build.zig --cache-dir "$EVIDENCE/cache" --prefix "$EVIDENCE" -Doptimize=ReleaseSafe verify-provider-usage
go run ./go/cmd/goxap validate --provider "$EVIDENCE/provider-usage-trace.json"
```

Expect exit 0 for both. The probe fails the build step unless it reads these
meters, which it prints in the `oxap usage` format:

- MiniMax `five_hour` 8% and `weekly` 19%, resetting at
  `2026-12-08T12:00:15.319Z` and `2026-12-14T18:52:32.477Z`.
- OpenRouter `key`: `25.5/100 usd 74.5 usd left ok`.
- DeepSeek `balance_cny`: `110.00 cny left ok`.
- Z.AI `mcp_monthly` `100% used 1000/1000 requests exhausted`, `weekly` 25% and
  `five_hour` 42%, each with its reset; then `five_hour` 7% without one.
- The uncapped OpenRouter key: `0.00000025 usd unlimited`.
- MiniMax without a plan: no meters, printed as `minimax-coding-plan no plan`.

Each request carries the catalogued URL, refuses redirects, and sends the
key as a bearer token, except Z.AI, which gets the bare key. A later MiniMax
read answering `invalid api key` in band prints `error` with both windows
`stale`. The last line is
`7 responses decoded, 1 refusal kept stale meters`. The validator
reports the trace of seven `provider.usage` exchanges, serialized by the
Provider server, as valid.
