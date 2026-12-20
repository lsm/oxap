# Rust OpenCode Go usage snapshot

`oxap-provider`'s `UsageCache` reads a catalogued usage endpoint once a minute
per provider and credential, and decodes OpenCode Go's quota windows the way
Zig's `provider/usage.zig` does. It replays the
[published OpenCode Go example](https://opencode.ai/docs/go/#usage) recorded in
`scripts/opencode-go-usage.json`, the same file the Zig journey uses. The
[four other decoders](rust-usage-decoders.md) have their own replay.

Run from the repository root:

```sh
(cd rust && cargo test --locked -p oxap-provider --test usage)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

Expect six passing tests and no other output from the checks. They show:

- The recorded response decodes to `five_hour` 30% ok, `weekly` 100%
  exhausted and `monthly` 50% ok, each with its recorded reset.
- Whole percents spelled `50.0`, `5e1` or `-0` read as 50, 50 and 0, as in Zig.
- A percent over 100 or fractional, a reset off the calendar, with an offset
  or before 1970, a missing window and an unknown status are all refused.
- Six queries send four fetches, each to the catalogued URL with
  `Bearer <key>`. A second read within the minute is served from the
  snapshot. A second credential has its own snapshot, and its redirect reads as
  `error` with no windows. A malformed refresh keeps three stale windows with
  their first observation time, and the next minute recovers them.
- A row with no usage source reads `unsupported`, a shape with no
  decoder reads `unavailable`, and an empty or CR/LF key reads `error`,
  all without a request.
- A global, row or file base URL on another origin reads `unavailable`, sends
  no request and does not show the earlier snapshot. The same origin under
  another path still reads the windows.
- `ProviderValidator` accepts every reading inside a `provider.usage.response`.
- Over loopback, `fetch_usage` returns a 302 without contacting its target
  and refuses a body over 64 KiB.

No live account is used. The Rust serve binding does not answer
`provider.usage.request` yet, so there is no CLI or service step to run.
