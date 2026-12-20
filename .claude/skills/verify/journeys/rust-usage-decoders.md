# Read plan windows, spend and balances in Rust

`oxap-provider`'s `UsageCache` decodes MiniMax, OpenRouter, DeepSeek and Z.AI
from the same four recordings as the [Zig journey](provider-usage-decoders.md),
which says where each came from. It makes no live requests and needs no key.

Run from the repository root:

```sh
(cd rust && cargo test --locked -p oxap-provider --test usage_decoders)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

Expect eight passing tests and no other output from the checks. They show:

- Each recording is requested from its catalogued URL with a bearer token,
  except Z.AI, which gets the bare key. `ProviderValidator` accepts every reading.
- MiniMax reads 8% and 19%. Its in-band refusal a minute later is an `error`
  that keeps both windows stale with their first observation time. A window
  without a limit is `unlimited`. A percent below 0 or over 100 is refused.
  An account without a plan reads `ok` with no windows.
- OpenRouter reads 25.5 of 100 USD with 74.5 left. `used` follows the key's
  reset period, and is absent for an unknown period or when the cap counts
  bring-your-own-key spend.
- Amounts keep the vendor's digits, and `2.5e-7` becomes `0.00000025`. An
  exponent beyond 30 is refused.
- DeepSeek reads 110.00 CNY. A zero balance, or an unavailable account, is
  `exhausted`. A repeated or unknown currency is refused.
- Z.AI reads the monthly tool quota as exhausted at 1000 of 1000, and 25% and
  42% windows. A token limit without a duration is the five-hour window. A
  repeated window or an unknown duration is refused.
