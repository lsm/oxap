import json
import subprocess
import sys

profile = "oxap.model-provider-core"
plan = {"provider_id": "opencode-go"}
cases = {
    "plan": plan,
    "all": {},
    "unknown": {"provider_id": "no-such-provider"},
    "grant": {**plan, "credential_ref": "missing"},
    "invalid": {"credential_ref": "missing"},
    "agent": plan,
}
frames = [
    json.dumps({
        "protocol": "oxap", "version": "0.2", "id": name,
        "profile": "oxap.agent-control-core" if name == "agent" else profile,
        "type": "provider.usage.request", "payload": payload,
    }) for name, payload in cases.items()
]
run = subprocess.run(
    [sys.argv[1], "serve", "provider", "--stdio"], env={},
    input="\n".join(frames) + "\n", text=True, capture_output=True,
    timeout=30, check=True,
)
lines = run.stdout.splitlines()
print(f"exit={run.returncode} replies={len(lines)}")
answers = {frame["in_reply_to"]: frame for frame in map(json.loads, lines)}
assert len(lines) == len(cases) and answers.keys() == cases.keys()
for name in ("plan", "all"):
    frame = answers[name]
    assert frame["type"] == "provider.usage.response", frame
    assert frame["profile"] == profile
    assert not {"inference_id", "sequence", "capability_revision"} & frame.keys()
    rows = frame["payload"]["providers"]
    assert len(rows) == len({row["provider_id"] for row in rows})
    if name == "plan":
        assert rows == [{**plan, "usage_status": "unavailable", "meters": []}]
for name, code in {
    "unknown": "model_not_found", "grant": "credential_missing",
    "invalid": "invalid_request", "agent": "protocol_violation",
}.items():
    frame = answers[name]
    assert frame["type"] == "error" and frame["payload"]["error"]["code"] == code, frame
print("PASS Rust Provider usage over stdio")
