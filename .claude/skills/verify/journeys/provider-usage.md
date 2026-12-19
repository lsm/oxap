# Provider usage frames

Build the three validator entry points with the shared schema. Run from the
repository root with a fresh evidence directory and the verification lock.

```sh
go build -o "$EVIDENCE/goxap" ./go/cmd/goxap
cargo build --manifest-path rust/Cargo.toml -p oxap-validation --example validate
zig build --build-file zig/build.zig -Doptimize=ReleaseSafe --prefix "$EVIDENCE"
export RUST_TARGET=$(python3 .claude/skills/verify/scripts/rust_workspace.py)
python3 - <<'PY'
import json, os, pathlib, subprocess
root = pathlib.Path(os.environ["EVIDENCE"])
commands = {
    "Go": [root / "goxap", "validate", "--format", "json", "--provider"],
    "Rust": [pathlib.Path(os.environ["RUST_TARGET"]) / "debug/examples/validate", "--provider"],
    "Zig": [root / "bin/oxap", "validate", "--format", "json"],
}
fixtures = json.loads(pathlib.Path("fixtures/manifest.json").read_text())["fixtures"]
cases = [f for f in fixtures if f["id"].startswith("provider-usage-")]
assert any(f["valid"] for f in cases) and any(not f["valid"] for f in cases)
errors = 0
for name, cmd in commands.items():
    for case in cases:
        result = subprocess.run(cmd + ["fixtures/" + case["path"]], capture_output=True, timeout=30)
        reports = json.loads(result.stdout)
        if isinstance(reports, dict):
            reports = [reports]
        assert reports
        diagnostics = [d for r in reports for d in r.get("diagnostics") or []]
        actual = {(d["phase"], d["code"]) for d in diagnostics}
        expected = {(case["phase"], code) for code in case["codes"]}
        print(name, case["id"], result.returncode, actual)
        errors += result.returncode != int(not case["valid"]) or actual != expected
print(len(cases) * len(commands), "checks,", errors, "mismatches")
raise SystemExit(bool(errors))
PY
```

Both filtered and unfiltered exchanges must exit 0. Invalid frames must exit 1
with only `schema_invalid`. No provider account or live traffic is needed.
