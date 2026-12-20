# Decision 0075 — Provider usage meters

Status: accepted 2026-12-19
Profile: `oxap.model-provider-core` version `0.2`
Amends [Decision 0061](0061-the-provider-profiles-validator-rules-and-schemas.md).

A caller needs quota and balance readings even when no inference is running.
These observations can include other clients' activity. Inference token counts
keep their existing meaning and spelling under Decision 0065.

### Provider usage frames

Each `provider.usage.request` and `provider.usage.response` MUST satisfy the
provider envelope and payload schemas, including the meter and freshness
constraints. A violation yields `schema_invalid` at frame scope. Neither frame
carries an inference id or sequence. Only the response carries `in_reply_to`.
A reading does not describe capabilities or require a capability revision.

Omit `provider_id` to read all configured providers. Otherwise return only the
named provider. An optional `credential_ref` requires `provider_id` and selects
only header observations for a live grant of that provider. Never fall back to
a different credential when a reference is supplied. Each entry in `providers` gives its `provider_id`, `usage_status`
and `meters`. Only the Provider profile carries this exchange.

- `ok` reports current observations.
- `unsupported` allows only meters observed in response headers.
- `unavailable` has no successful reading and an empty list.
- `error` retains previous observations. Every returned meter has `stale: true`
  exactly when the status is `error`.

A meter id is stable within its provider. Report observed values only. Omit
unknown amounts and reset times. A decimal string has an optional minus sign,
digits and an optional fractional part with digits after the point. This keeps
monetary precision and distinguishes a measured zero from an absent amount.
A percentage may be fractional, from 0 through 100 inclusive. Observation and
reset times use RFC 3339 with an explicit offset or UTC designator.
