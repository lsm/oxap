# Design: provider quota, usage and low-price coding plans

Status: design, not implemented. Written 2026-12-19 against `main` at
`bc02883871`. Vendor facts were read from each vendor's own docs that day.
Prices and quotas change often, so step 1 re-checks them.

## Problem

A user wants to see how much of each provider they have left: the limit, what
is used, what remains, when it resets, and what it cost. The answer should look
the same whether the credential is a metered API key or a subscription. Many
vendors now sell a monthly coding plan that buys far more usage than the same
money buys at per-token prices. Those plans should be first-class providers,
not rows that merely happen to work.

## What exists today

- Per-message token counts. The `usage` object (`schema/v0.1/common.schema.json`)
  carries input, cache, output, reasoning and total tokens on run and inference
  terminals. It has no cost and no limit.
- Retry on rate limit. The Zig Anthropic and OpenAI-completions clients retry a
  `429` and honour `Retry-After` (`max_rate_limit_retries` in `zig/src/ai_types.zig`).
  When a 429 asks for more than the configured maximum delay (60 seconds by
  default), the client returns the provider error immediately.
- Codex account limits are not read. The 0.167.0 ledger lists
  `GetAccountRateLimitsResponse` and `AccountRateLimitsUpdatedNotification`
  as unused (`research/codex-app-server-0.167.0-mapping.md`).
- Claude's `rate_limit_event` is named in the Go and Rust native types and
  never surfaced. No corpus records one.
- The provider catalog already models offerings: `offering` is `api_key`,
  `coding_plan` or `subscription`. Ten `coding_plan` rows exist. `status: current`
  is what puts a row first in the list.

Nothing in any tree answers "how much do I have left".

## Design

### One shape: a meter

Every source is turned into a list of meters. A meter is one limit:

| Member | Meaning |
| --- | --- |
| `id` | Stable within a provider, e.g. `five_hour`, `weekly`, `monthly`, `requests`, `balance` |
| `kind` | `window` (a quota that resets), `rate` (per-minute API limit), `spend` (money used against a cap) or `balance` (prepaid money left) |
| `unit` | `requests`, `tokens`, `credits`, `usd`, `cny` or `percent` |
| `used`, `limit`, `remaining` | Decimal strings; any may be absent |
| `used_percent` | 0–100 when the vendor reports only a percentage |
| `resets_at` | RFC 3339 time, absent when the vendor does not say |
| `status` | `ok`, `warning`, `exhausted` or `unlimited` |
| `source` | `endpoint` or `headers` |
| `observed_at` | When it was read |
| `stale` | True when the last refresh failed and this is the previous reading |

An absent member means unknown, never zero, as Decision 0065 already rules for
token counts. Money stays a decimal string so no tree rounds it.

### Where meters come from

1. **A usage endpoint.** When the vendor has one, the catalog row names it and
   oxap calls it with the credential that row already uses for inference. The
   URL comes only from the catalog, must share the row's origin policy, and a
   redirect is an error rather than followed, so the credential never reaches
   another host. Each response shape gets one small decoder.
2. **Response headers.** Every inference response's rate-limit headers update
   a per-credential snapshot. Anthropic sends `anthropic-ratelimit-requests-*`,
   `-input-tokens-*` and `-output-tokens-*`. OpenAI sends `x-ratelimit-*-requests`
   and `-tokens`. This is free and needs no extra request. A header meter is
   never refreshed without traffic, so it expires: once its `resets_at` has
   passed, or 60 seconds after `observed_at` when it has no reset, it is
   dropped from the response rather than shown as current.

Only observed vendor data is reported. There is no local spend estimate: it
would miss other clients on the same account and could not be told apart from
billed spend.

Harness limits (Claude's `rate_limit_event`, Codex's `account/rateLimits/read`)
live in the agent profile, not here. They are a later decision, after this
design ships; the current Codex app-server README documents the read.

### How it is exposed

- Provider profile: one new pair, `provider.usage.request` and
  `provider.usage.response`. It takes an optional provider id and returns, per
  provider, `usage_status` and meters. It is served only where the Provider
  profile is selected; a binding serving only the Agent profile does not
  answer it (Decision 0070: a single selection serves only its profile).
- Snapshots are keyed by provider id and a SHA-256 of the credential, held
  in memory only. A rotated or second credential gets its own snapshot;
  nothing carries over.
- The endpoint is read at most once per minute. Between reads the last
  endpoint result is returned with its `observed_at`, merged with the header
  snapshot.
- `usage_status` is `ok`, `unsupported` (the row has no usage source),
  `unavailable` (never read successfully) or `error` (the last read failed). On
  `error` the previous meters stay, marked `stale`.
- CLI: `oxap usage [provider]` prints one line per meter, with its age when
  stale, and exits non-zero on `error`. An expired header meter is not
  printed.
- TUI: the status line shows the tightest unexpired meter of the active
  provider, with its age when stale, and nothing when none is left. It skips
  tool-only quotas such as Z.AI's `mcp_monthly`, because inference still works
  when one is spent. `oxap usage` lists them.

Admin-only reports (Anthropic's Usage and Cost API, OpenAI's organization
usage) are out of scope: they need a separate admin credential, and this
design adds no new credential.

### Vendor table

Checked 2026-12-19. "Endpoint" means the vendor documents it, or publishes the
client that calls it. "Unknown" means no official source was found.

| Row | Billing | Usage source | Source |
| --- | --- | --- | --- |
| `openai` | metered | headers | [rate limits](https://developers.openai.com/api/docs/guides/rate-limits) |
| `anthropic` | metered | headers | [rate limits](https://docs.claude.com/en/api/rate-limits) |
| `openrouter` | metered | `GET /api/v1/key`: spend, per-key limit and remaining | [limits](https://openrouter.ai/docs/api/reference/limits) |
| `deepseek` | metered | `GET /user/balance`: balance left | [balance](https://api-docs.deepseek.com/api/get-user-balance) |
| `openai-codex` | subscription | unknown on the native path; the harness read is a later decision | [app-server README](https://github.com/openai/codex/blob/main/codex-rs/app-server/README.md) |
| `opencode-go` | plan, $10/month (Go Plus $40) | `GET /inference/go/v1/usage`: 5-hour, weekly, monthly percent and reset | [OpenCode Go](https://opencode.ai/docs/go/) |
| `minimax-coding-plan` | plan (now named M Plan) | `GET /backend/account/token_plan/remains_percent`: 5-hour and weekly percent and reset | [usage rules](https://platform.minimax.io/docs/m-plan/usage-rules.md) |
| `zai-coding-plan` | plan, from $18/month; credits per 5 hours and per week | `GET /api/monitor/usage/quota/limit`, called by Z.AI's own open-source usage plugin; not in the API reference; the plugin is documented for the Personal plan only | [plan](https://docs.z.ai/devpack/overview), [plugin](https://docs.z.ai/devpack/extension/usage-query-plugin) |
| `kimi` | plan, 5-hour window | unknown: console only | [membership](https://www.kimi.com/code/docs/en/kimi-code/membership.html) |
| `tencent-coding-plan` | plan, 40 CNY/month Lite; requests per 5 hours, week, month | unknown: console only. Terms forbid use outside coding tools | [Coding Plan](https://cloud.tencent.com/document/product/1772/128947) |
| `alibaba-coding-plan` | plan, $50/month; Lite closed to new buyers | unknown: console only | [Coding Plan](https://www.alibabacloud.com/help/en/model-studio/coding-plan) |
| `volcengine-coding-plan`, `xiaomi-token-plan-*` | plan | unknown: docs not reachable when checked | catalog `docs` links |

A plan with no usage source reports `usage_status: unsupported`, plus any
header meters the vendor sends.

### What first-class means

A coding-plan row is first-class when it is `status: current` and these
observable outcomes hold, in Zig, Go and Rust alike:

1. With a real plan key, `oxap usage <id>` exits 0 and prints every window
   the vendor's console shows, with a used percent and reset time matching the
   console.
2. With a revoked key it prints `error` and exits non-zero, and no request
   leaves for any host but the catalog's.
3. Login and a models listing succeed with that key.
4. A verify journey replays a recorded response through the decoder, so CI
   guards the shape without a key.
5. Where the vendor sends rate-limit headers, a header meter from a recorded
   response stops being printed, with no new inference, once its reset time
   has passed, and 60 seconds after it was read when it has no reset time.
   The journey checks both with a fake clock.

A row whose usage is unknown can be `current` but is not first-class.

Targets: `opencode-go` and `minimax-coding-plan`, which document an endpoint;
`minimax-coding-plan` moves to `current` and its display name is updated.
`zai-coding-plan` follows if its endpoint answers a non-Personal key, or is
marked Personal-only. `kimi` stays `current` without usage. The rest stay
`supported` until a vendor documents a usage source.

The Kimi row needs a check before promotion. Its `global` endpoint is
`api.moonshot.ai`, which is the metered platform. Kimi's docs give
`api.kimi.ai/coding/v1` as the overseas Kimi Code URL.

## Implementation steps

Each step is one PR, small enough to review alone, with Zig, Go and Rust
landing together where a step touches runtime code. Line counts are
production code per tree.

| # | Step | Lines |
| --- | --- | --- |
| 1 | Decision record, schema `meter` def, `provider.usage.*` pair, validator rule, fixtures | ~120 shared |
| 2 | Catalog `usage` member (URL, shape id) and schema; MiniMax rename and promotion; Kimi URL fix | ~60 shared |
| 3 | Vertical slice: OpenCode Go decoder, keyed snapshot, `provider.usage` in `oxap serve` and the SDKs, `oxap usage` | ~200 each |
| 4 | Decoders: MiniMax, OpenRouter, DeepSeek, Z.AI | ~140 each |
| 5 | Header snapshot for Anthropic and OpenAI wires | ~120 each |
| 6 | TUI status-line meter | ~80 Zig |

Out of scope: buying, topping up or changing a plan; any login to a vendor
console; storing a usage history; admin-key reports; estimated spend; harness
limits.
