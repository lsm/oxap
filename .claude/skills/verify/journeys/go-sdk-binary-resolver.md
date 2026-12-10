# Go SDK runtime binary resolver journey

After changing the Go SDK binary resolver or its environment precedence, run:

```sh
python3 .claude/skills/verify/scripts/go-sdk-binary-resolver.py --output-dir /tmp/oxap-go-resolver-<unique-name>
```

The script builds a standalone consumer of the public `go/sdk` package and
resolves a fake runtime through every step: local `zig-out` builds, `PATH`, and
a real checksum-verified download from a loopback HTTP server. Only `oxap` and
the `OXAP_SDK_BINARY_*` variables resolve: an `oapx` in a local build or on
`PATH`, and `OAP_SDK_BINARY_PATH` or `OAP_SDK_BINARY_URL` alone, must end in
`runtime binary not found` with no download requested. Inspect the
per-case stdout/stderr files and the requested URL log; a skipped case is not a
pass. No provider, credentials or network beyond loopback are used.
