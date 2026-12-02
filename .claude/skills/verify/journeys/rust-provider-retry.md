# Rust provider retry budget

`Attempts` and `retry_after_millis` in `oxap-provider` decide whether and how
long to wait before retrying a provider request, ported from `Attempts` and
`extractRetryDelayFromHeader` in `zig/src/utils/retry.zig`. The caller passes
the jitter draw and the clock, so the decision itself is deterministic.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test retry)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `retry` test must pass and show that:

- transport errors back off 1, 2 and 4 seconds, then give up, capped at the
  maximum delay;
- 500, 502, 503 and 504 share that budget, and any other status is not
  retried;
- 429 has its own budget, eight by default, doubling to the cap, jittered
  within 20 percent and never past the cap, and neither budget spends the
  other;
- a long configured 429 budget keeps waiting the cap on every later try and
  never drops to a zero wait;
- a server delay within the maximum replaces the computed wait, and one
  beyond it is ignored;
- `Retry-After` reads whole seconds, refusing anything that overflows, and an
  IMF-fixdate HTTP date as the time left until it.

Divergence from Zig: `parseHttpDate` there counts days from year 1 rather than
1970, so every HTTP date lands decades ahead and is always over the cap. Rust
counts from 1970.
