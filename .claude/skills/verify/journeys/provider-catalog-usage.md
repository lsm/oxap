# Provider catalog usage sources

Build `oxap` using the shared setup in `SKILL.md`, then run from the repository
root with a fresh evidence directory and the verification lock. The run uses an
empty `HOME`, a throwaway Keychain service and no provider key, and sends no
network traffic.

```sh
go build -o "$EVIDENCE/goxap" ./go/cmd/goxap
zig build --build-file zig/build.zig -Doptimize=ReleaseSafe --prefix "$EVIDENCE"
export OXAP_KEYCHAIN_SERVICE="oxap-test-$(uuidgen)"
python3 - <<'PY'
import json, os, pathlib, subprocess, tempfile
root = pathlib.Path(os.environ["EVIDENCE"])
home = tempfile.mkdtemp(dir=root)
env = {"PATH": "/usr/bin:/bin", "HOME": home, "NODE_ENV": "test",
       "OXAP_KEYCHAIN_SERVICE": os.environ["OXAP_KEYCHAIN_SERVICE"]}
listed = subprocess.run([root / "bin/oxap", "auth", "providers", "--json"],
                        env=env, cwd=home, capture_output=True, timeout=60)
print("oxap auth providers exit", listed.returncode)
names = {p["id"]: p["name"] for p in json.loads(listed.stdout)["providers"]}
order = list(names)
catalog = json.loads(pathlib.Path("providers/catalog.json").read_text())["providers"]
current = [row["id"] for row in catalog if row.get("status") == "current"]
urls = subprocess.run([root / "goxap", "providers", "catalog-urls", "--format=json"],
                      capture_output=True, timeout=60)
print("goxap catalog-urls exit", urls.returncode)
kimi = {e.get("region"): e for e in json.loads(urls.stdout)["endpoints"] if e["id"] == "kimi"}
usage = {row["id"]: row["usage"]["shape"] for row in catalog if "usage" in row}
checks = {
    "MiniMax is listed by its plan name": names.get("minimax-coding-plan") == "MiniMax M Plan",
    "MiniMax is listed among the current rows": order.index("minimax-coding-plan") < len(current) and "minimax-coding-plan" in current,
    "Kimi global lists from Kimi Code": kimi["global"]["models_url"] == "https://api.kimi.ai/coding/v1/models",
    "Kimi global requests Kimi Code": kimi["global"]["request_url"] == "https://api.kimi.ai/coding/v1/chat/completions",
    "Kimi china is unchanged": kimi["china"]["request_url"] == "https://api.kimi.com/coding/v1/chat/completions",
    "usage sources are the documented five": usage == {"openrouter": "openrouter_key", "deepseek": "deepseek_balance", "zai-coding-plan": "zai_quota_limit", "opencode-go": "opencode_go", "minimax-coding-plan": "minimax_remains"},
}
for name, ok in checks.items():
    print("PASS" if ok else "FAIL", name)
failed = sum(not ok for ok in checks.values()) + bool(listed.returncode) + bool(urls.returncode)
print(len(checks), "checks,", failed, "failures")
raise SystemExit(bool(failed))
PY
journey_status=$?
security delete-generic-password -s "$OXAP_KEYCHAIN_SERVICE" >/dev/null 2>&1
echo "journey exit $journey_status"
```

Require `journey exit 0` and every line `PASS`. `go run ./go/cmd/goxap check` separately
fails a usage URL whose origin none of its row's endpoints shares, and the Zig
build refuses the same catalog, so the row's credential cannot be sent to
another host.
