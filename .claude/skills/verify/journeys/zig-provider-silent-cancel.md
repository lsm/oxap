# oxap settles a cancel while its provider is silent

`oxap serve --config` with raw Provider stdio answers `inference.cancel.request` for a live
inference with `accepted: true` and then settles that inference with
`inference.failed` carrying `aborted`, even when the provider has sent part of
a reply and then stopped sending. Nothing from the stream is delivered after
that terminal.

Build oxap, then run the check from the repository root:

```sh
zig build --build-file zig/build.zig -Doptimize=ReleaseSafe
python3 .claude/skills/verify/scripts/zig-provider-silent-cancel.py "$PWD/zig/zig-out/bin/oxap"
python3 .claude/skills/verify/scripts/zig-provider-silent-cancel.py "$PWD/zig/zig-out/bin/oxap" --idle-timeout
```

The script starts a loopback DeepSeek-shaped provider that streams one chunk
and then holds the response open, and runs oxap with a temporary `HOME` holding
a placeholder key in `.oxap/auth.json`, a unique `OXAP_KEYCHAIN_SERVICE`, and
`DEEPSEEK_BASE_URL` pointing at the loopback provider. No key is placed in the
environment. Require `verdict: PASS`, exit 0, a terminal of `inference.failed`
with code `aborted`, and `provider still silent: True`, which proves the
settle did not wait for the provider. A build from before the fix prints
`terminal: null` and `verdict: FAIL`.

The second invocation uses the Provider HTTP binding and sets
`OXAP_PROVIDER_STREAM_IDLE_TTL_MS` to 1000. Require exit 0 and an HTTP stream
that closes about one second after a delta while the upstream connection
is still held open.
