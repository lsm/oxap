#!/usr/bin/env python3
"""Replay the staged skill fixtures through oxap validate."""
import json
from pathlib import Path
import subprocess
import sys

root = Path(__file__).resolve().parents[4]
fixtures = root / "fixtures"
manifest = json.loads((fixtures / "manifest.json").read_text())
binary = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else root / "zig/zig-out/bin/oxap"
prefixes = (sys.argv[2],) if len(sys.argv) > 2 else ("skill-choice-", "skills-list-")
count = 0
for fixture in manifest["fixtures"]:
    if not fixture["id"].startswith(prefixes):
        continue
    result = subprocess.run(
        [str(binary), "validate", "--format=json", str(fixtures / fixture["path"])],
        cwd=root, capture_output=True, text=True, timeout=30,
    )
    (report,) = json.loads(result.stdout)
    codes = sorted({diagnostic["code"] for diagnostic in report["diagnostics"]})
    expected = sorted(fixture.get("codes") or [])
    print(f"{fixture['id']}: exit={result.returncode} {codes}", flush=True)
    assert "unjudged" not in report and codes == expected and result.returncode == int(bool(expected)), report
    count += 1
expected_counts = {
    ("skill-choice-", "skills-list-"): 19,
    ("unexcludable-",): 8,
    ("session-selection-",): 6,
}
assert count == expected_counts[prefixes]
print(f"PASS {count} Zig skills fixtures")
