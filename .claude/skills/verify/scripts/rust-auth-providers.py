import json
from pathlib import Path
import subprocess
import sys
import tempfile


def listing(binary, flags, fixture):
    with tempfile.TemporaryDirectory() as home:
        env = {"HOME": home, "NODE_ENV": "test"}
        if fixture:
            env["OXAP_TEST_FIXTURE_PROVIDER"] = "TrUe"
        result = subprocess.run(
            [binary, "auth", "providers", *flags],
            cwd=home,
            env=env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            timeout=15,
        )
    if result.returncode or result.stderr:
        raise SystemExit(f"{binary} exited {result.returncode}: {result.stderr!r}")
    return result.stdout


zig, rust = (Path(arg).resolve(strict=True) for arg in sys.argv[1:])
for fixture in (False, True):
    for flags in ([], ["--json"]):
        expected = listing(zig, flags, fixture)
        actual = listing(rust, flags, fixture)
        if actual != expected:
            raise SystemExit(f"Zig: {expected!r}\nRust: {actual!r}")
        count = len(json.loads(actual)["providers"] if flags else actual.splitlines())
        if not count:
            raise SystemExit("Provider listing is empty")
        print(f"{flags or ['text']} fixture={fixture}: Zig=0 Rust=0 providers={count}")
