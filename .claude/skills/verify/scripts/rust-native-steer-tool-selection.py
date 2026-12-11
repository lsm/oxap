#!/usr/bin/env python3
"""Drive oxap-rust-hub's native oxap session: a run's tool choice and a steer."""
import argparse
import http.server
import json
import os
from pathlib import Path
import queue
import subprocess
import sys
import tempfile
import threading
import uuid

ROOT = Path(__file__).resolve().parents[4]
WAIT = 30


class Peer(http.server.BaseHTTPRequestHandler):
    asked = []
    release = threading.Event()

    def log_message(self, *_):
        pass

    def reply(self, kind, body):
        data = body.encode()
        self.send_response(200)
        self.send_header("content-type", kind)
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        self.reply("application/json", json.dumps({"data": [{"id": "fixture"}]}))

    def do_POST(self):
        length = int(self.headers.get("content-length", 0))
        body = json.loads(self.rfile.read(length) or b"{}")
        Peer.asked.append(body)
        said = json.dumps(body.get("messages", []))
        if "change course" in said:
            delta, reason = {"content": "steered"}, "stop"
        elif "hold on" in said:
            Peer.release.wait(WAIT)
            delta, reason = {"content": "first answer"}, "stop"
        elif '"role": "tool"' in said:
            delta, reason = {"content": "done"}, "stop"
        else:
            call = {"index": 0, "id": "call-0", "type": "function",
                    "function": {"name": "Write",
                                 "arguments": json.dumps({"path": "left-out.txt", "content": "x"})}}
            delta, reason = {"tool_calls": [call]}, "tool_calls"
        chunks = [{"choices": [{"delta": delta}]},
                  {"choices": [{"delta": {}, "finish_reason": reason}]}]
        stream = "".join(f"data: {json.dumps(chunk)}\n\n" for chunk in chunks)
        self.reply("text/event-stream", stream + "data: [DONE]\n\n")


class Hub:
    def __init__(self, binary, home, base, log):
        config = {"agent": {"stdio": "multi_session",
                            "adapters": {"native": {"type": "oxap",
                                                    "model": "openai/openai-completions@fixture"}}}}
        path = home / "service.json"
        path.write_text(json.dumps(config))
        self.keychain = f"oxap-test-{uuid.uuid4()}"
        env = {"PATH": os.environ["PATH"], "HOME": str(home),
               "OXAP_KEYCHAIN_SERVICE": self.keychain,
               "OPENAI_API_KEY": "fixture", "OPENAI_BASE_URL": base}
        self.child = subprocess.Popen([binary, "serve", "--config", str(path)], cwd=home, env=env,
                                      stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                      stderr=log, text=True)
        self.lines = queue.Queue()
        self.events = []
        self.asked = 0
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.child.stdout:
            self.lines.put(json.loads(line))

    def send(self, op, request):
        self.asked += 1
        request.update(id=self.asked, op=op)
        self.child.stdin.write(json.dumps(request) + "\n")
        self.child.stdin.flush()
        return self.asked

    def until(self, wanted):
        while True:
            line = self.lines.get(timeout=WAIT)
            if "envelope" in line:
                self.events.append(line["envelope"])
            if wanted(line):
                return line

    def ask(self, op, request):
        asked = self.send(op, request)
        return self.until(lambda line: line.get("id") == asked and "ok" in line)

    def stop(self):
        try:
            self.child.stdin.close()
            try:
                self.child.wait(timeout=WAIT)
            except subprocess.TimeoutExpired:
                self.child.kill()
                self.child.wait()
        finally:
            if sys.platform == "darwin":
                subprocess.run(["security", "delete-generic-password", "-s", self.keychain],
                               capture_output=True)


def envelope(kind, payload):
    return {"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core",
            "type": kind, "id": f"{kind}-{uuid.uuid4().hex[:8]}", "session_id": "s",
            "payload": payload}


def submit(text, **extra):
    message = {"role": "user", "content": [{"type": "text", "text": text}]}
    payload = {"session_id": "s", "delivery": "auto", "messages": [message], **extra}
    return {"session_id": "s", "request": envelope("session.message.submit.request", payload)}


def tools_of(body):
    return sorted(tool["function"]["name"] for tool in body.get("tools", []))


def check(hub):
    opened = hub.ask("open", {"adapter": "native",
                              "request": envelope("session.open.request", {"session_id": "s"})})
    assert opened["ok"], opened
    listed = hub.ask("tools", {"session_id": "s"})["result"]["payload"]["tools"]
    names = sorted(tool["name"] for tool in listed)
    assert {"Read", "Write"} <= set(names), names
    hub.ask("events", {"session_id": "s"})

    refused = hub.ask("submit", submit("hi", tool_choice={"allowed": [], "disallowed": []}))
    assert refused["ok"] is False, refused
    no_run = hub.ask("submit", submit("change course", delivery="steer"))
    assert no_run["ok"] is False, no_run

    chosen = hub.ask("submit", submit("write it", tool_choice={"allowed": ["Read"]}))
    assert chosen["ok"], chosen
    hub.until(lambda line: line.get("envelope", {}).get("type") == "run.completed")
    failed = [e for e in hub.events if e["type"] == "action.call.failed"]
    assert failed and failed[0]["payload"]["error"]["code"] == "refused_by_policy", failed
    offered = [tools_of(body) for body in Peer.asked]
    assert offered == [["Read"], ["Read"]], offered

    held = hub.ask("submit", submit("hold on"))
    run_id = held["result"]["payload"]["run_id"]
    steered = hub.ask("submit", submit("change course", delivery="steer", target_run_id=run_id))
    assert steered["ok"] and steered["result"]["payload"]["admission"] == "steered", steered
    Peer.release.set()
    hub.until(lambda line: line.get("envelope", {}).get("type") == "run.completed"
              and line["envelope"].get("run_id") == run_id)
    applied = [e for e in hub.events if e["type"] == "run.steer.applied"]
    assert len(applied) == 1 and applied[0]["payload"]["boundary"] == "turn", applied
    assert "change course" in json.dumps(Peer.asked[-1]["messages"]), Peer.asked[-1]
    assert tools_of(Peer.asked[-1]) == names, tools_of(Peer.asked[-1])
    return {"refused_choice": refused, "refused_steer": no_run, "call_failed": failed[0],
            "steer": steered, "applied": applied[0], "offered": [tools_of(b) for b in Peer.asked]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--binary", required=True)
    args = parser.parse_args()
    output = Path(args.output_dir).resolve()
    output.mkdir(parents=True, exist_ok=False)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Peer)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{server.server_address[1]}"
    with tempfile.TemporaryDirectory() as home, open(output / "hub.stderr", "w") as log:
        hub = Hub(args.binary, Path(home), base, log)
        try:
            evidence = check(hub)
        finally:
            (output / "events.json").write_text(json.dumps(hub.events, indent=1))
            (output / "provider-requests.json").write_text(json.dumps(Peer.asked, indent=1))
            hub.stop()
            server.shutdown()
    (output / "evidence.json").write_text(json.dumps(evidence, indent=1))
    print(f"PASS hub exit {hub.child.returncode}; evidence in {output}")


if __name__ == "__main__":
    main()
