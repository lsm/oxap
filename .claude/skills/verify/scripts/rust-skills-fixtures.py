#!/usr/bin/env python3
"""Replay the staged skill fixtures through the public Rust validator."""
import json
from pathlib import Path
import subprocess
import sys

root = Path(__file__).resolve().parents[4]
fixtures = root / "fixtures"
manifest = json.loads((fixtures / "manifest.json").read_text())
command = [
    "cargo", "run", "--quiet", "--locked", "--manifest-path", "rust/Cargo.toml",
    "-p", "oxap-validation", "--example", "validate", "--",
]
prefixes = tuple(sys.argv[1:]) or ("skill-choice-", "skills-list-")
count = 0
for fixture in manifest["fixtures"]:
    if not fixture["id"].startswith(prefixes):
        continue
    result = subprocess.run(
        command + [str(fixtures / fixture["path"])],
        cwd=root, capture_output=True, text=True, timeout=300,
    )
    if not result.stdout:
        raise RuntimeError(result.stderr)
    report = json.loads(result.stdout)
    codes = sorted({diagnostic["code"] for diagnostic in report["diagnostics"] or []})
    expected = sorted(fixture.get("codes") or [])
    print(f"{fixture['id']}: exit={result.returncode} {codes}", flush=True)
    assert codes == expected and result.returncode == int(bool(expected)), report
    count += 1
assert count > 0
print(f"PASS {count} Rust selection fixtures")
