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
  The rate-limit response headers are not kept.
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
| `source` | `endpoint`, `headers`, `harness` or `estimate` |
| `observed_at` | When it was read |

An absent member means unknown, never zero, as Decision 0065 already rules for
token counts. Money stays a decimal string so no tree rounds it.

### Where meters come from

1. **A usage endpoint.** When the vendor has one, the catalog row names it and
   oxap calls it with the row's own credential. Each response shape gets one
   small decoder.
2. **Response headers.** Every inference response's rate-limit headers update
   a per-credential snapshot. Anthropic sends `anthropic-ratelimit-requests-*`,
   `-input-tokens-*` and `-output-tokens-*`. OpenAI sends `x-ratelimit-*-requests`
   and `-tokens`. This is free and needs no extra request.
3. **The harness.** The Claude adapter turns `rate_limit_event` into meters.
   The Codex adapter calls `account/rateLimits/read` and follows
   `account/rateLimits/updated`. The current Codex app-server README documents
   the read, including monthly spend in `usd` with `used`, `limit`,
   `remainingPercent` and `resetsAt`.
4. **An estimate.** For a metered key with no spend endpoint, cost is tokens
   times the model's catalog price, marked `source: estimate`. Only where the
   catalog has a price.

### How it is exposed

- Provider profile: one new pair, `provider.usage.request` and
  `provider.usage.response`. It takes an optional provider id and returns
  meters per provider. It reads the endpoint at most once per minute and
  otherwise returns the header and harness snapshot.
- Agent profile: no new type. A harness adapter publishes its meters through
  the same provider pair, so a client asks one place.
- CLI: `oxap usage [provider]` prints one line per meter.
- TUI: the status line shows the tightest meter of the active provider.

Admin-only endpoints stay opt-in. Anthropic's Usage and Cost API and OpenAI's
organization usage need an admin key. oxap never asks for one and reads them
only when the user configures one.

### Vendor table

Checked 2026-12-19. "Endpoint" means the vendor documents it, or publishes the
client that calls it. "Unknown" means no official source was found.

| Row | Billing | Usage source | Source |
| --- | --- | --- | --- |
| `openai` | metered | headers; org usage with an admin key | [rate limits](https://developers.openai.com/api/docs/guides/rate-limits) |
| `anthropic` | metered | headers; Usage and Cost API with an admin key | [rate limits](https://docs.claude.com/en/api/rate-limits), [usage and cost](https://docs.claude.com/en/api/usage-cost-api) |
| `openrouter` | metered | `GET /api/v1/key`: spend, per-key limit and remaining | [limits](https://openrouter.ai/docs/api/reference/limits) |
| `deepseek` | metered | `GET /user/balance`: balance left | [balance](https://api-docs.deepseek.com/api/get-user-balance) |
| `openai-codex` | subscription | harness `account/rateLimits/read`; native path unknown | [app-server README](https://github.com/openai/codex/blob/main/codex-rs/app-server/README.md) |
| Claude subscription (via the `claude` adapter) | subscription | harness `rate_limit_event` | the Claude Agent SDK ledger |
| `opencode-go` | plan, $10/month (Go Plus $40) | `GET /inference/go/v1/usage`: 5-hour, weekly, monthly percent and reset | [OpenCode Go](https://opencode.ai/docs/go/) |
| `minimax-coding-plan` | plan (now named M Plan) | `GET /backend/account/token_plan/remains_percent`: 5-hour and weekly percent and reset | [usage rules](https://platform.minimax.io/docs/m-plan/usage-rules.md) |
| `zai-coding-plan` | plan, from $18/month; credits per 5 hours and per week | `GET /api/monitor/usage/quota/limit`, called by Z.AI's own open-source usage plugin; not in the API reference | [plan](https://docs.z.ai/devpack/overview), [plugin](https://docs.z.ai/devpack/extension/usage-query-plugin) |
| `kimi` | plan, 5-hour window | unknown: console only | [membership](https://www.kimi.com/code/docs/en/kimi-code/membership.html) |
| `tencent-coding-plan` | plan, 40 CNY/month Lite; requests per 5 hours, week, month | unknown: console only. Terms forbid use outside coding tools | [Coding Plan](https://cloud.tencent.com/document/product/1772/128947) |
| `alibaba-coding-plan` | plan, $50/month; Lite closed to new buyers | unknown: console only | [Coding Plan](https://www.alibabacloud.com/help/en/model-studio/coding-plan) |
| `volcengine-coding-plan`, `xiaomi-token-plan-*` | plan | unknown: docs not reachable when checked | catalog `docs` links |

A plan with no usage source still gets meters from headers where the vendor
sends them, and from `429` errors as `status: exhausted`.

### What first-class means

A coding-plan row is first-class when all four hold:

1. `status: current` in the catalog, so it is listed first.
2. A usage source: an endpoint decoder, or a recorded "unknown" with the
   vendor link.
3. Its login flow and models listing work in Zig, Go and Rust alike.
4. A journey file under the verify skill that reads its meters from a recorded
   response.

Promote now: `opencode-go`, `zai-coding-plan` and `kimi` are already `current`,
and gain usage. `minimax-coding-plan` moves to `current`, because it has a
documented endpoint and its display name is out of date. The rest stay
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
| 2 | Catalog `usage` member (URL, shape id, auth) and schema; MiniMax rename and promotion; Kimi URL fix | ~60 shared |
| 3 | Header snapshot for Anthropic and OpenAI wires | ~120 each |
| 4 | Endpoint decoders: OpenRouter, DeepSeek, OpenCode Go, MiniMax, Z.AI | ~180 each |
| 5 | `provider.usage` in `oxap serve` and the SDKs, `oxap usage` CLI | ~150 each |
| 6 | Claude `rate_limit_event` and Codex `account/rateLimits` in the adapters, with a recorded corpus line | ~120 each |
| 7 | Estimated spend from catalog prices | ~80 each |
| 8 | TUI status-line meter | ~80 Zig |

Out of scope: buying, topping up or changing a plan; any login to a vendor
console; storing a usage history.
