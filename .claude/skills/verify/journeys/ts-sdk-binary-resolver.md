# TypeScript SDK runtime binary resolver journey

After changing the TypeScript SDK binary resolver, its environment precedence or
its bundled-package lookup, run:

```sh
npm ci --ignore-scripts --include=dev
python3 .claude/skills/verify/scripts/ts-sdk-binary-resolver.py --output-dir /tmp/oxap-ts-resolver-<unique-name>
```

The script builds the SDK and a standalone consumer of the public entry point,
then resolves a fake runtime through every step: the bundled platform package,
local `zig-out` builds, `PATH`, and a real checksum-verified download from a
loopback HTTP server. With nothing found it falls back to the bare `oxap`
name, and an `OXAP_SDK_BINARY_URL` without `OXAP_SDK_BINARY_SHA256` is refused
before any download. Inspect the per-case stdout/stderr files and the requested URL
log; a skipped case is not a pass. No provider, credentials or network beyond
loopback are used.
