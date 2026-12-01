# Python SDK runtime binary resolver journey

After changing the Python SDK binary resolver or its environment precedence,
run from the repository root:

```sh
python3 .claude/skills/verify/scripts/python-sdk-binary-resolver.py --output-dir /tmp/oap-python-resolver-<unique-name>
```

The script runs a standalone consumer of the public `oxap_sdk.binary` entry
point against a fake runtime through every step: local `zig-out` builds, `PATH`,
and a real checksum-verified download from a loopback HTTP server. Only `oxap` and the
`OXAP_SDK_BINARY_*` variables resolve: an `oapx` in a local build or on `PATH`,
and `OAP_SDK_BINARY_PATH` or `OAP_SDK_BINARY_URL` alone, must fall through to
the bare `oxap` name with no download requested, and `OAP_SDK_BINARY_SHA256`
satisfies neither an `OXAP_SDK_BINARY_URL` nor a URL passed in the options. Inspect the per-case stdout/stderr
files and the requested URL log; a skipped case is not a pass. Pass
`--python` to select an interpreter; no provider, credentials or network beyond
loopback are used.
