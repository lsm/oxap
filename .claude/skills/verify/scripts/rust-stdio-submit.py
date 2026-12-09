import json
import os
from pathlib import Path
import select
import subprocess
import sys
import tempfile


def envelope(kind, ident, **payload):
    return {
        "protocol": "oxap",
        "version": "0.2",
        "profile": "oxap.agent-control-core",
        "id": ident,
        "type": kind,
        "session_id": "s",
        "payload": {"session_id": "s", **payload},
    }


def check(process):
    def call(ident, op, **fields):
        request = {"id": ident, "op": op, **fields}
        process.stdin.write(json.dumps(request).encode() + b"\n")
        process.stdin.flush()
        assert select.select([process.stdout], [], [], 15)[0], request
        response = json.loads(process.stdout.readline())
        print(json.dumps(response, sort_keys=True))
        assert response["id"] == ident, response
        return response

    def admitted(response, kind, request_id, admission):
        result = response["result"]
        assert result["type"] == kind, response
        assert result["in_reply_to"] == request_id, response
        assert result["session_id"] == result["payload"]["session_id"] == "s", response
        assert result["payload"]["admission"] == admission, response
        assert result["run_id"] == result["payload"]["run_id"], response
        return result["run_id"]

    assert call(1, "open", adapter="memory",
                request=envelope("session.open.request", "open"))["ok"]
    messages = [{"role": "user", "content": "Run the scripted turn."}]
    run = admitted(
        call(2, "submit", session_id="s", request=envelope(
            "session.message.submit.request", "submit", delivery="auto", messages=messages)),
        "session.message.submit.response", "submit", "started",
    )
    steered = admitted(
        call(3, "submit", session_id="s", request=envelope(
            "session.message.submit.request", "steer", delivery="steer", messages=messages)),
        "session.message.submit.response", "steer", "steered",
    )
    assert steered == run, steered
    cancel = envelope("run.cancel.request", "cancel", run_id=run)
    cancel["run_id"] = run
    assert call(4, "cancel", session_id="s", request=cancel)["ok"]
    refused = call(5, "submit", session_id="s", request=envelope(
        "session.compact.request", "refused", delivery="steer"))
    assert refused["error"]["code"] == "unsupported_feature", refused
    compaction = admitted(
        call(6, "submit", session_id="s", request=envelope(
            "session.compact.request", "compact", delivery="auto")),
        "session.compact.response", "compact", "started",
    )
    assert compaction != run, compaction
    assert call(7, "close", session_id="s")["ok"]
    process.stdin.close()
    code = process.wait(timeout=15)
    print(f"Rust hub exit {code}; checked 7 correlated replies")
    assert code == 0, code


def main():
    binary = Path(sys.argv[1]).resolve()
    with tempfile.TemporaryDirectory(prefix="oxap-stdio-submit.") as home:
        env = {"PATH": os.environ["PATH"], "HOME": home, "TMPDIR": home, "NODE_ENV": "test"}
        with subprocess.Popen(
            [binary, "serve", "--stdio"], cwd=home, env=env,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        ) as process:
            try:
                check(process)
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait(timeout=15)


if __name__ == "__main__":
    main()
