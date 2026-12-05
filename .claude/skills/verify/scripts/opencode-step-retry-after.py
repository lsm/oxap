import argparse
import http.server
import json
import os
from pathlib import Path
import queue
import runpy
import subprocess
import tempfile
import threading

SHARED = runpy.run_path(str(Path(__file__).with_name("opencode-pi-model-endpoint.py")))
ROOT = SHARED["ROOT"]
exchange = SHARED["exchange"]
OpenCode = SHARED["OpenCode"]
SCENARIO = SHARED["PARITY"] / "opencode/scenario.jsonl"


class RateLimitedOpenCode(OpenCode):
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.path == "/api/session":
            self.reply({"data": {"id": self.session, "model": self.model, "projectID": "prj_fixture",
                                 "time": {"created": 1, "updated": 1}}})
        elif self.path == f"/api/session/{self.session}/prompt":
            self.reply({"data": {"id": body["id"], "sessionID": self.session, "type": "user",
                                 "time": {"created": 1}, "payload": {"text": body["text"]},
                                 "delivery": body["delivery"]}})
            self.server.events.put([
                (kind, {**fields, "inboxID": body["id"]} if kind == "inbox.delivered" else fields)
                for kind, fields in self.server.frames
            ])
        else:
            self.send_error(404)


def verify(command, env, opening, submit, expected_error, expected_delay):
    terminal_types = {"run.failed", "run.completed", "run.cancelled"}
    def terminal(line):
        return (line.get("id") == 3 and line.get("ok") is False
                or line.get("envelope", {}).get("type") in terminal_types)

    with subprocess.Popen(command, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          bufsize=0) as hub:
        try:
            opened = exchange(hub, [{"id": 1, "op": "open", "adapter": "opencode", "request": opening}],
                              lambda line: line.get("id") == 1)
            assert b"session.open.response" in opened, opened.decode()
            exchange(hub, [{"id": 2, "op": "events", "session_id": "s1"}], lambda line: line.get("id") == 2)
            events = exchange(hub, [{"id": 3, "op": "submit", "session_id": "s1", "request": submit}], terminal)
            failed = json.loads(events.splitlines()[-1]).get("envelope", {})
            actual = failed.get("payload", {})
            assert failed.get("type") == "run.failed", failed
            assert all(actual["error"].get(key) == value for key, value in expected_error.items()), failed
            if expected_delay is None:
                assert "retry_after_ms" not in actual, failed
            else:
                assert actual.get("retry_after_ms") == expected_delay, failed
            events += exchange(hub, [{"id": 4, "op": "close", "session_id": "s1"}],
                               lambda line: line.get("id") == 4)
            tail, _ = hub.communicate(timeout=10)
            assert hub.returncode == 0, f"hub exit={hub.returncode}"
            count = sum(json.loads(line).get("envelope", {}).get("type") in terminal_types
                        for line in (events + tail).splitlines())
            assert count == 1, f"terminal events={count}"
        finally:
            if hub.poll() is None:
                hub.kill()
                hub.wait(timeout=10)
    print(f"{Path(command[0]).name}: exit=0, failures={count}, "
          f"code={actual['error']['code']}, retry_after_ms={actual.get('retry_after_ms', 'absent')}")


def verify_case(args, version, frames, requests, expected_error, expected_delay):
    with tempfile.TemporaryDirectory() as tmp, http.server.ThreadingHTTPServer(
        ("127.0.0.1", 0), RateLimitedOpenCode
    ) as server:
        server.version = version
        server.events = queue.Queue()
        server.frames = frames
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            if args.verb == "rust":
                endpoint = f"http://127.0.0.1:{server.server_port}"
                env = {"PATH": os.environ["PATH"], "HOME": tmp, "NODE_ENV": "test"}
                result = subprocess.run(
                    [str(args.binary.resolve()), endpoint, "step-failure"],
                    env=env, check=True, capture_output=True, timeout=10,
                )
                actual = json.loads(result.stdout)
                assert all(actual["error"].get(key) == value for key, value in expected_error.items()), actual
                assert actual.get("retry_after_ms") == expected_delay, actual
                print(f"Rust session: exit=0, failures=1, code={actual['error']['code']}, "
                      f"retry_after_ms={actual.get('retry_after_ms', 'absent')}")
                return
            config = Path(tmp) / "hub.json"
            entry = {"type": "opencode", "endpoint": f"http://127.0.0.1:{server.server_port}",
                     "working_directory": tmp}
            adapters = {"adapters": {"opencode": entry}}
            config.write_text(json.dumps(adapters if args.verb == "hub" else {
                "agent": {"stdio": "multi_session", "save_sessions": False, **adapters}}))
            env = {"PATH": os.environ["PATH"], "HOME": tmp, "NODE_ENV": "test"}
            command = [str(args.binary.resolve()), args.verb, "--config", str(config)]
            if args.verb == "hub":
                command.insert(2, "--stdio")
            verify(command, env, *requests, expected_error, expected_delay)
        finally:
            server.shutdown()
            thread.join()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--verb", default="serve", choices=("serve", "hub", "rust"))
    args = parser.parse_args()
    catalog = json.loads((ROOT / "harnesses/opencode.json").read_text())
    current = next(v for v in catalog["versions"] if v["status"] == "current")
    fixture = ROOT / current["corpus"] / "step-failure"
    native = [json.loads(line)["raw"] for line in (fixture / "native.jsonl").read_text().splitlines()]
    expected = json.loads((fixture / "expected-oxap.json").read_text())[-1]["payload"]
    scenario = {frame["type"]: frame for frame in map(json.loads, SCENARIO.read_text().splitlines())}
    requests = (scenario["session.open.request"], scenario["session.message.submit.request"])
    frames = [(event["type"].removeprefix("session."), event["data"]) for event in native]
    step = next(fields for kind, fields in frames if kind == "step.failed")
    version = current["admits"][0]
    verify_case(args, version, frames, requests, expected["error"], expected["retry_after_ms"])
    step["retryAfterMs"] = 0
    verify_case(args, version, frames, requests, expected["error"], 0)
    step["retryAfterMs"] = None
    verify_case(args, version, frames, requests, expected["error"], expected["retry_after_ms"])
    del step["retryAfterMs"]
    step["error"]["retryAfterMs"] = 0
    verify_case(args, version, frames, requests, expected["error"], 0)
    del step["error"]["retryAfterMs"]
    verify_case(args, version, frames, requests, expected["error"], None)
    step["retryAfterMs"] = 1500
    verify_case(args, version, frames, requests, expected["error"], 1500)
    del step["retryAfterMs"]
    for target in (step, step["error"]):
        for invalid in (-1, 1.5, "1500"):
            target["retryAfterMs"] = invalid
            verify_case(args, version, frames, requests, {"code": "opencode_invalid_step_event"}, None)
        del target["retryAfterMs"]
        target["unexpected"] = 1
        verify_case(args, version, frames, requests, {"code": "opencode_invalid_step_event"}, None)
        del target["unexpected"]



if __name__ == "__main__":
    main()
