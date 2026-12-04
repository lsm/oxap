from pathlib import Path
import subprocess
import sys
import tempfile

SYNOPSES = (
    "providers [--json]",
    "login --provider <id> [--json]",
    "mcp-login --endpoint <url>",
    "mcp-status --endpoint <url>",
)
CASES = (
    (),
    ("unknown",),
    ("logout",),
    ("providers", "--unknown"),
    ("providers", "--json", "--json"),
    ("login",),
    ("login", "--provider"),
    ("login", "--provider", "test-fixture", "--unknown"),
    ("mcp-login",),
    ("mcp-login", "--endpoint", "https://example.invalid", "--unknown"),
    ("mcp-status",),
    ("mcp-status", "--url", "https://example.invalid"),
)


def invoke(binary, args):
    with tempfile.TemporaryDirectory() as home:
        result = subprocess.run(
            [binary, "auth", *args],
            cwd=home,
            env={"HOME": home, "NODE_ENV": "test"},
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=10,
        )
        assert not (Path(home) / ".oxap").exists(), "Invalid CLI arguments touched auth state"
    return result


def usage(result, bin_name):
    lines = result.stderr.splitlines()
    prefix = f"  {bin_name} auth "
    diagnostic = lines[-1] if lines else ""
    if bin_name == "oxap":
        diagnostic = next((line for line in lines if line.startswith("error: ")), "")
    return (
        result.returncode,
        result.stdout,
        lines[0] if lines else "",
        tuple(line.removeprefix(prefix) for line in lines if line.startswith(prefix)),
        diagnostic,
    )


def main():
    assert sys.platform == "linux", "Run this CLI comparison on Linux"
    zig, rust = (Path(arg).resolve(strict=True) for arg in sys.argv[1:])
    mismatches = 0
    for args in CASES:
        expected = usage(invoke(zig, args), "oxap")
        assert expected == (1, "", "Usage:", SYNOPSES, "error: InvalidArgument"), expected
        actual = usage(invoke(rust, args), "oxap-rust-hub")
        matches = actual == expected
        print(f"auth {' '.join(args)}: Zig={expected[0]} Rust={actual[0]} "
              f"{'same usage' if matches else 'different usage'}")
        mismatches += not matches
    print(f"{len(CASES)} calls compared, {mismatches} mismatches")
    return int(mismatches != 0)


if __name__ == "__main__":
    sys.exit(main())
