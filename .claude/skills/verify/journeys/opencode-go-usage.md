# Read OpenCode Go quota windows

Run under the verify lock with a fresh evidence directory. The probe uses
the [published OpenCode Go example](https://opencode.ai/docs/go/#usage)
recorded in `scripts/opencode-go-usage.json`. Only the HTTP fetch and
monotonic clock are simulated for the snapshot. The Provider exchange
checks a row without an endpoint and an unknown id.

```sh
zig build --build-file zig/build.zig --cache-dir "$EVIDENCE/cache" --prefix "$EVIDENCE" -Doptimize=ReleaseSafe install verify-provider-usage
mkdir "$EVIDENCE/home"
env -i HOME="$EVIDENCE/home" OXAP_KEYCHAIN_SERVICE="oxap-test-$(uuidgen)" "$EVIDENCE/bin/oxap" usage opencode-go
env -i HOME="$EVIDENCE/home" "$EVIDENCE/bin/oxap" usage kimi
```

Expect exit 0 for these commands. The probe starts a quota read, dispatches
discovery while the usage worker owns the request, and drains the response
queue. Expect `discovery delivered before usage` followed by a usage reply
correlated to `query`.
The reply to `typo` must carry `model_not_found`.
The file override, environment override and malformed configuration each
report `unavailable, 0 fetches`. The file case allows credential forwarding
for inference. Usage still cannot send a gateway key to the catalogued host.
The three windows show 30%, 100% exhausted and 50% with their recorded
resets. A redirect on the second credential returns error with no windows.
A malformed refresh on the first retains three stale windows and their
original observation time. Expect six queries, four fetches and three
recovered windows. The isolated CLI prints `opencode-go unavailable` and
`kimi unsupported`. Linux SDK smoke jobs exercise the same filtered request
through the real configured service. No live account is required.

With the same isolated home, run the CLI with an unknown provider.
Expect exit 1, empty stdout and `no such provider` on stderr.

```sh
env -i HOME="$EVIDENCE/home" "$EVIDENCE/bin/oxap" usage opencode-typo
```
