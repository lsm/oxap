import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory


def frame(kind, identifier, payload, **scope):
    return {"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core",
            "type": kind + ".request", "id": identifier, "payload": payload, **scope}


def submit(identifier, policy):
    return frame("session.message.submit", identifier, {
        "session_id": "demo", "delivery": "auto", "tool_choice": policy,
        "messages": [{"role": "user", "content": "verify selection"}],
    }, session_id="demo")


def reply(frames, request, kind):
    replies = [answer for answer in frames if answer.get("in_reply_to") == request]
    if len(replies) != 1 or replies[0]["type"] != kind:
        raise ValueError(f"{request}: expected one {kind}, observed {replies}")
    return replies[0]


def main():
    feature = "run.tool_selection"
    requests = [
        frame("protocol.initialize", "init", {
            "protocol_versions": ["0.2"], "profiles": ["oxap.agent-control-core"],
            "participant": {"id": "verify"},
        }),
        frame("capabilities", "cap", {}),
        frame("session.open", "open", {"session_id": "demo"}, session_id="demo"),
        submit("omit", {"allowed": []}),
        submit("deny", {"disallowed": ["unknown", "scripted_tool"]}),
        submit("unknown", {"allowed": ["scripted_tool", "unknown"]}),
        submit("allow", {"allowed": ["scripted_tool"]}),
    ]
    with TemporaryDirectory(prefix="oap-unexcludable-") as work:
        command = sys.argv[1:]
        if not command:
            binary = Path(work) / "goxap"
            subprocess.run(["go", "build", "-o", binary, "./go/cmd/goxap"], check=True, timeout=120)
            command = [binary, "serve", "agent"]
        env = {"PATH": os.environ["PATH"], "HOME": work, "TMPDIR": work,
               "NODE_ENV": "test", "OXAP_KEYCHAIN_SERVICE": work}
        process = subprocess.run(command, cwd=work, env=env,
                                 input="".join(json.dumps(request) + "\n" for request in requests),
                                 text=True, capture_output=True, timeout=30, check=True)

    frames = [json.loads(line) for line in process.stdout.splitlines()]
    descriptor = reply(frames, "cap", "capabilities.response")
    constraint = descriptor["payload"]["features"][feature]["constraints"]["unexcludable"]
    if constraint != ["scripted_tool"]:
        raise ValueError(f"unexpected unexcludable tool list: {constraint}")
    print(f"descriptor {descriptor['capability_revision']}: unexcludable={constraint}")
    for request, tool in {"omit": "scripted_tool", "deny": "scripted_tool", "unknown": "unknown"}.items():
        err = reply(frames, request, "error.response")["payload"]["error"]
        if err["code"] != "unsupported_feature" or err["details"] != {
            "feature": feature, "reason": "unsatisfiable", "tool": tool,
        }:
            raise ValueError(f"{request}: unexpected refusal {err}")
        print(f"{request}: {err['code']} {err['details']['reason']} tool={tool}")
    allowed = reply(frames, "allow", "session.message.submit.response")
    if allowed["payload"]["admission"] != "started":
        raise ValueError(f"allow: unexpected admission {allowed}")
    print("PASS memory unexcludable: 1 descriptor, 3 refusals, 1 started run, endpoint exit=0")


if __name__ == "__main__":
    main()
