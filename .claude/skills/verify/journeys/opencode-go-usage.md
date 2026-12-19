# Read OpenCode Go quota windows

Run under the verify lock with a fresh evidence directory. The probe uses
the [published OpenCode Go example](https://opencode.ai/docs/go/#usage)
recorded in `scripts/opencode-go-usage.json`. Only the HTTP fetch and
monotonic clock are simulated for the snapshot. The Provider exchange
separately exercises a row without an endpoint.

```sh
zig build --build-file zig/build.zig --cache-dir "$EVIDENCE/cache" --prefix "$EVIDENCE" -Doptimize=ReleaseSafe install verify-provider-usage
mkdir "$EVIDENCE/home"
env -i HOME="$EVIDENCE/home" OXAP_KEYCHAIN_SERVICE="oxap-test-$(uuidgen)" "$EVIDENCE/bin/oxap" usage opencode-go
env -i HOME="$EVIDENCE/home" "$EVIDENCE/bin/oxap" usage kimi
```

Expect exit 0 throughout. The Provider reply must correlate to `query`.
The three windows show 30%, 100% exhausted and 50% with their recorded
resets. A redirect on the second credential returns error with no windows.
A malformed refresh on the first retains three stale windows and their
original observation time. Expect six queries, four fetches and three
recovered windows. The isolated CLI prints `opencode-go unavailable` and
`kimi unsupported`. Linux SDK smoke jobs exercise the same filtered request
through the real configured service. No live account is required.
