# Zig Azure OpenAI Responses over loopback

The probe calls the production Zig Azure provider API with a synthetic deployment.
It passes a literal fixture header in the request options and uses no live account.

Follow the shared isolation and verification mutex in SKILL.md. Build from the
repository root and run the probe on the designated test host:

```sh
zig build --build-file zig/build.zig build-azure-provider-probe -Doptimize=ReleaseSafe
(
  scratch=$(mktemp -d "${TMPDIR:-/tmp}/oxap-azure.XXXXXX")
  trap 'rm -rf "$scratch"' EXIT
  python3 - "$scratch" <<'PY'
import subprocess
import sys

scratch = sys.argv[1]
result = subprocess.run(
    ["zig/zig-out/bin/azure-provider-probe"],
    env={"HOME": scratch, "TMPDIR": scratch, "PATH": "/usr/bin:/bin", "NODE_ENV": "test"},
    timeout=20,
)
print(f"probe-exit={result.returncode}")
sys.exit(result.returncode)
PY
)
```

Require exit 0 and `PASS: 2 Azure provider scenarios`. In both cases the peer
checks the POST target, built-in API key and content type, custom model header,
and inference body. The successful response splits one SSE line across reads
and yields just `ready` with a length stop and usage of 5 input and 2 output
tokens. The rejection produces one POST and returns the HTTP 429 status and
provider detail even with rate-limit retries enabled.

The Zig provider CI group runs the same probe.
