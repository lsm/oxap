import argparse
import http.client
import json
import os
from pathlib import Path
import queue
import subprocess
import tempfile
import threading
import uuid

STARTED = "endpoint.shutdown.started"


def envelope(kind, payload, session=None):
    value = {"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core",
             "type": kind, "id": str(uuid.uuid4()), "payload": payload}
    if session:
        value["session_id"] = session
    return value


class Process:
    def __init__(self, command, root, name):
        self.errors = (root / f"{name}-stderr.txt").open("w")
        env = {"PATH": os.environ["PATH"], "HOME": str(root / "home"), "NODE_ENV": "test"}
        self.process = subprocess.Popen(command, cwd=Path.cwd(), env=env, stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=self.errors, text=True)
        self.lines = queue.Queue()
        self.seen = []
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.process.stdout:
            self.lines.put(json.loads(line))
        self.lines.put(None)

    def write(self, value):
        self.process.stdin.write(json.dumps(value) + "\n")
        self.process.stdin.flush()

    def until(self, match):
        for line in self.seen:
            if match(line):
                return line
        while True:
            line = self.lines.get(timeout=60)
            assert line is not None, "process exited; inspect its stderr file"
            self.seen.append(line)
            if match(line):
                return line

    def finish(self):
        code = self.process.wait(timeout=30)
        while True:
            line = self.lines.get(timeout=30)
            if line is None:
                break
            self.seen.append(line)
        self.process.stdin.close()
        self.errors.close()
        return code


def hub_journey(goxap, root):
    hub = Process([goxap, "hub", "--stdio"], root, "hub")
    number = 0

    def call(op, **fields):
        nonlocal number
        number += 1
        asked = number
        hub.write({"id": asked, "op": op, **fields})
        return hub.until(lambda line: line.get("id") == asked and "event" not in line)

    def submit(session, delivery):
        reply = call("submit", session_id=session, request=envelope("session.message.submit.request", {
            "session_id": session, "delivery": delivery, "messages": [{"role": "user", "content": "run"}]}, session))
        return reply["result"]["payload"]["run_id"]

    subscriptions = {}
    for session in ("busy", "watch"):
        reply = call("open", adapter="memory", request=envelope("session.open.request", {"session_id": session}, session))
        assert reply.get("result", {}).get("type") == "session.open.response", reply
        call("events", session_id=session)
        subscriptions[number] = session
    running = submit("busy", "auto")
    hub.until(lambda line: (line.get("envelope") or {}).get("type") == "action.permission.requested")
    queued = submit("busy", "queue")
    graceful = call("shutdown", request={"mode": "graceful"})
    call("shutdown", request={"mode": "graceful"})
    forced = call("shutdown", request={"mode": "force"})
    code = hub.finish()
    heard = {sub: [line["envelope"] for line in hub.seen
                   if line.get("event") == "envelope" and line.get("id") == sub
                   and line["envelope"].get("type") == STARTED] for sub in subscriptions}
    print(f"hub exit={code} running={running} queued={queued}")
    print(f"hub graceful={graceful.get('result')} force outcome={forced['result']['outcome']}")
    for sub, envelopes in heard.items():
        print(f"hub subscription {sub} ({subscriptions[sub]}) heard {[e['payload'] for e in envelopes]}")
    assert code == 0, code
    assert graceful["result"]["lost"] == [{"session_id": "busy", "run_id": queued}], graceful
    for sub, envelopes in heard.items():
        assert [e["payload"] for e in envelopes] == [
            {"mode": "graceful", "lost": [{"session_id": "busy", "run_id": queued}]},
            {"mode": "force"}], (sub, envelopes)
        for e in envelopes:
            assert e["id"].startswith("oxap-shutdown-"), e
            assert "sequence" not in e and "session_id" not in e and "run_id" not in e, e
    return hub.seen


def agent_journey(binary, root, service_config=False):
    command = [binary, "serve", "agent", "--backend", "memory"]
    if service_config:
        config = root / "oxap-agent.json"
        config.write_text(json.dumps({"agent": {"stdio": "raw", "adapter": "memory", "adapters": {"memory": {"type": "memory"}}}}))
        command = [binary, "serve", "--config", str(config)]
    agent = Process(command, root, f"{Path(binary).name}-agent")

    def ask(kind, payload, session=None):
        request = envelope(kind, payload, session)
        agent.write(request)
        return agent.until(lambda line: line.get("in_reply_to") == request["id"])

    ask("session.open.request", {"session_id": "busy"}, "busy")
    ask("session.message.submit.request", {"session_id": "busy", "delivery": "auto",
                                           "messages": [{"role": "user", "content": "run"}]}, "busy")
    graceful = ask("endpoint.shutdown.request", {"mode": "graceful"})
    ask("endpoint.shutdown.request", {"mode": "graceful"})
    forced = ask("endpoint.shutdown.request", {"mode": "force"})
    code = agent.finish()
    started = [line for line in agent.seen if line.get("type") == STARTED]
    print(f"agent exit={code} graceful={graceful['payload']['outcome']} force={forced['payload']['outcome']}")
    print(f"agent announcements={[line['payload'] for line in started]}")
    assert code == 0, code
    assert [line["payload"] for line in started] == [{"mode": "graceful"}, {"mode": "force"}], started
    for line in started:
        if not service_config:
            assert line["id"].startswith("oxap-shutdown-"), line
        assert "sequence" not in line and "session_id" not in line, line
    return agent.seen


def http_journey(binary, root, service_config=False):
    errors = (root / f"{Path(binary).name}-http-stderr.txt").open("w")
    env = {"PATH": os.environ["PATH"], "HOME": str(root / "home"), "NODE_ENV": "test"}
    command = [binary, "hub", "--addr", "127.0.0.1:0"]
    if service_config:
        config = root / "oxap-http.json"
        config.write_text(json.dumps({"agent": {"http": "127.0.0.1:0", "adapters": {"memory": {"type": "memory"}}}}))
        command = [binary, "serve", "--config", str(config)]
    hub = subprocess.Popen(command, env=env, stdin=subprocess.DEVNULL,
                           stdout=subprocess.PIPE, stderr=errors, text=True)
    address = hub.stdout.readline().strip().removeprefix("listening on http://")
    host, port = address.rsplit(":", 1)

    def post(path, value):
        connection = http.client.HTTPConnection(host, int(port), timeout=30)
        connection.request("POST", path, json.dumps(value), {"Content-Type": "application/json"})
        response = connection.getresponse()
        body = json.loads(response.read())
        connection.close()
        assert response.status == 200, (path, response.status, body)
        return body

    def submit(session, delivery):
        reply = post(f"/sessions/{session}/submit", envelope("session.message.submit.request", {
            "session_id": session, "delivery": delivery, "messages": [{"role": "user", "content": "run"}]}, session))
        return reply["payload"]["run_id"]

    frames = {}
    readers = []

    def read(session, connected):
        connection = http.client.HTTPConnection(host, int(port), timeout=60)
        connection.request("GET", f"/sessions/{session}/events")
        response = connection.getresponse()
        assert response.status == 200, response.status
        connected.set()
        frame = {}
        for raw in response:
            line = raw.decode().rstrip("\n")
            if line == "":
                if frame:
                    frames[session].append(frame)
                frame = {}
            elif ": " in line and not line.startswith(":"):
                field, value = line.split(": ", 1)
                frame[field] = value

    for session in ("busy", "watch"):
        reply = post("/adapters/memory/sessions", envelope("session.open.request", {"session_id": session}, session))
        assert reply.get("type") == "session.open.response", reply
        frames[session] = []
        connected = threading.Event()
        reader = threading.Thread(target=read, args=(session, connected), daemon=True)
        reader.start()
        assert connected.wait(30), session
        readers.append(reader)
    running = submit("busy", "auto")
    queued = submit("busy", "queue")
    graceful = post("/shutdown", {"mode": "graceful"})
    post("/shutdown", {"mode": "graceful"})
    forced = post("/shutdown", {"mode": "force"})
    code = hub.wait(timeout=30)
    for reader in readers:
        reader.join(30)
    errors.close()
    print(f"http exit={code} running={running} queued={queued}")
    print(f"http graceful={graceful} force outcome={forced['outcome']}")
    kept_for = "held" if "held" in graceful else "lost"
    assert graceful[kept_for] == [{"session_id": "busy", "run_id": queued}], graceful
    for session, seen in frames.items():
        started = [frame for frame in seen if json.loads(frame.get("data", "{}")).get("type") == STARTED]
        print(f"http stream {session} heard {[json.loads(frame['data'])['payload'] for frame in started]}")
        assert [json.loads(frame["data"])["payload"] for frame in started] == [
            {"mode": "graceful", kept_for: [{"session_id": "busy", "run_id": queued}]},
            {"mode": "force"}], (session, started)
        for frame in started:
            value = json.loads(frame["data"])
            if not service_config:
                assert value["id"].startswith("oxap-shutdown-"), value
            assert "id" not in frame and "event" not in frame, frame
            assert "sequence" not in value and "session_id" not in value and "run_id" not in value, value
    assert code == 0, code
    return frames


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--goxap")
    parser.add_argument("--oxap")
    parser.add_argument("--output-dir", required=True)
    args = parser.parse_args()
    output = Path(args.output_dir)
    output.mkdir(parents=True, exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="oxap-go-shutdown."))
    assert args.goxap or args.oxap, "name --goxap, --oxap or both"
    if args.goxap:
        goxap = str(Path(args.goxap).resolve())
        (output / "hub-lines.json").write_text(json.dumps(hub_journey(goxap, root), indent=2))
        (output / "agent-lines.json").write_text(json.dumps(agent_journey(goxap, root), indent=2))
        (output / "http-frames.json").write_text(json.dumps(http_journey(goxap, root), indent=2))
    if args.oxap:
        oxap = str(Path(args.oxap).resolve())
        (output / "oxap-agent-lines.json").write_text(json.dumps(agent_journey(oxap, root, service_config=True), indent=2))
        (output / "oxap-http-frames.json").write_text(json.dumps(http_journey(oxap, root, service_config=True), indent=2))
    print("PASS")


if __name__ == "__main__":
    main()
