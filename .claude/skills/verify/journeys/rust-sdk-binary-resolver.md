# Rust SDK runtime binary resolver journey

After changing the Rust SDK binary resolver or its environment precedence, run
from the repository root:

```sh
python3 .claude/skills/verify/scripts/rust-sdk-binary-resolver.py --output-dir /tmp/oxap-rust-resolver-<unique-name>
```

The script builds a standalone consumer crate with a path dependency on
`rust/sdk` (with the `download` feature) and resolves a fake runtime through
every step: local `zig-out` builds, `PATH`, and a real checksum-verified
download from a loopback HTTP server. Only `oxap` and the
`OXAP_SDK_BINARY_*` variables resolve: an `oapx` in a local build or on `PATH`,
and `OAP_SDK_BINARY_PATH` or `OAP_SDK_BINARY_URL` alone, must fall through to
the bare `oxap` name with no download requested, and `OAP_SDK_BINARY_SHA256`
satisfies neither an `OXAP_SDK_BINARY_URL` nor a URL passed in the options. Inspect the per-case stdout/stderr files and the requested URL log; a
skipped case is not a pass. The first build compiles the workspace, so allow a
few minutes; no provider, credentials or network beyond loopback are used.
