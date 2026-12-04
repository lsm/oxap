# Python SDK runtime binary resolver journey

After changing the Python SDK binary resolver or its environment precedence,
run from the repository root:

```sh
python3 .claude/skills/verify/scripts/python-sdk-binary-resolver.py --output-dir /tmp/oxap-python-resolver-<unique-name>
```

The script runs a standalone consumer of the public `oxap_sdk.binary` entry
point against a fake runtime through every step: local `zig-out` builds, `PATH`,
and a real checksum-verified download from a loopback HTTP server. With nothing
found it falls back to the bare `oxap` name, an `OXAP_SDK_BINARY_URL` without a
checksum is refused before any download, and a URL passed in the options takes
the `OXAP_SDK_BINARY_SHA256` checksum. Inspect the per-case stdout/stderr
files and the requested URL log; a skipped case is not a pass. Pass
`--python` to select an interpreter; no provider, credentials or network beyond
loopback are used.
