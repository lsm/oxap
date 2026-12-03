# Copilot token renewal during inference

Run on Linux from the repository root:

```sh
python3 .claude/skills/verify/scripts/rust-copilot-wire.py --renewal --output-dir /tmp/oxap-copilot-renewal-<unique-name>
```

The consumer runs the Rust provider stdio endpoint with a preloaded Copilot
model and a synthetic login in an isolated home. The exchange uses a fake
GitHub token endpoint, and chat requests reach a loopback HTTP server.
Require exit 0 and `passed=6/6`. Inspect `results.json` for these outcomes:

- A fresh token reaches chat with no exchange. An expired token is renewed
  before chat and the replacement is persisted with the original login data.
- A 401 or 403 can trigger one exchange and one retry. A second auth refusal
  ends the inference with `credential_rejected`.
- A failed exchange preserves the stored login. Expiry with a failed exchange
  sends no chat request and reports `credential_expired`. An exchange failure
  after a chat auth refusal reports `credential_rejected`.

The Zig reference is the provider server's expiry, auth retry and failed
refresh cases in `zig/src/protocol/provider/server.zig`. Its legacy wire
reports `auth_refresh_failed`. The Rust journey asserts the provider
profile's credential error codes. Live GitHub and startup model discovery
are outside the journey.
