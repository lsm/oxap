#!/usr/bin/env python3
import argparse
import http.server
import json
import os
import queue
import subprocess
import sys
import tempfile
import threading
import uuid

QUESTIONS = {
    "title": "Deploy",
    "questions": [
        {"id": "env", "prompt": "Where?", "kind": "single_choice",
         "options": [{"id": "prod", "label": "Production"}, {"id": "dev", "label": "Development"}]},
        {"id": "note", "prompt": "Why?", "kind": "text", "required": False},
    ],
}

told = []


class Model(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        self.reply("application/json", json.dumps({"data": [{"id": "fixture"}]}))

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        told.append(body)
        results = [m for m in body["messages"] if m.get("role") == "tool"]
        if results:
            delta, reason = {"content": "deploying"}, "stop"
        else:
            call = {"index": 0, "id": "call-ask", "type": "function",
                    "function": {"name": "request_user_input", "arguments": json.dumps(QUESTIONS)}}
            delta, reason = {"tool_calls": [call]}, "tool_calls"
        chunks = [{"choices": [{"delta": delta}]}, {"choices": [{"delta": {}, "finish_reason": reason}]}]
        text = "".join(f"data: {json.dumps(c)}\n\n" for c in chunks) + "data: [DONE]\n\n"
        self.reply("text/event-stream", text)

    def reply(self, kind, text):
        data = text.encode()
        self.send_response(200)
        self.send_header("content-type", kind)
        self.send_header("content-length", str(len(data)))
        self.send_header("connection", "close")
        self.end_headers()
        self.wfile.write(data)


def envelope(kind, payload):
    return {"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core",
            "type": kind, "id": kind, "session_id": "s", "payload": payload}


class Hub:
    def __init__(self, binary, home, base, log):
        config = {"agent": {"stdio": "multi_session",
                            "adapters": {"native": {"type": "oxap", "model": "openai/openai-completions@fixture"}}}}
        path = os.path.join(home, "service.json")
        with open(path, "w") as f:
            json.dump(config, f)
        env = {"PATH": os.environ["PATH"], "HOME": home, "OPENAI_API_KEY": "fixture",
               "OPENAI_BASE_URL": base, "OXAP_KEYCHAIN_SERVICE": f"oxap-test-{uuid.uuid4()}"}
        self.child = subprocess.Popen([binary, "serve", "--config", path], cwd=home, env=env,
                                      stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.lines = queue.Queue()
        self.log = log
        self.asked = 0
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.child.stdout:
            self.log.write(line)
            self.lines.put(json.loads(line))

    def send(self, op, request):
        self.asked += 1
        request.update({"id": self.asked, "op": op})
        self.child.stdin.write(json.dumps(request) + "\n")
        self.child.stdin.flush()
        return self.asked

    def until(self, wanted):
        seen = []
        while not seen or not wanted(seen[-1]):
            seen.append(self.lines.get(timeout=20))
        return seen

    def ask(self, op, request):
        asked = self.send(op, request)
        answer = self.until(lambda line: line.get("id") == asked and "ok" in line)[-1]
        return answer

    def close(self):
        self.child.kill()
        self.child.wait()


def event(kind):
    return lambda line: line.get("envelope", {}).get("type") == kind


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", required=True)
    parser.add_argument("--output-dir", required=True)
    args = parser.parse_args()
    os.makedirs(args.output_dir, exist_ok=True)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{server.server_port}"
    failures = []

    def check(name, ok, detail=""):
        print(("PASS " if ok else "FAIL ") + name + (f": {detail}" if detail and not ok else ""))
        if not ok:
            failures.append(name)

    with tempfile.TemporaryDirectory() as home, open(os.path.join(args.output_dir, "hub.jsonl"), "w") as log:
        hub = Hub(args.binary, home, base, log)
        try:
            opened = hub.ask("open", {"adapter": "native", "request": envelope("session.open.request", {"session_id": "s"})})
            check("open", opened["ok"], opened)
            tools = hub.ask("tools", {"session_id": "s"})["result"]["payload"]["tools"]
            check("tools list request_user_input", any(t["name"] == "request_user_input" for t in tools))
            hub.ask("events", {"session_id": "s"})
            message = {"role": "user", "content": [{"type": "text", "text": "ship"}]}
            submit = envelope("session.message.submit.request", {"session_id": "s", "delivery": "auto", "messages": [message]})
            hub.send("submit", {"session_id": "s", "request": submit})
            requested = hub.until(event("user.input.requested"))[-1]["envelope"]
            asked = requested["payload"]
            check("question title", asked["title"] == "Deploy", asked)
            check("required defaults true", asked["questions"][0].get("required") is True, asked)
            state = hub.ask("state", {"session_id": "s"})["result"]["payload"]
            check("session waits for input", state.get("status") == "waiting_for_input", state)

            def resolution(answers):
                payload = {k: asked[k] for k in ("interaction_id", "requested_by", "responded_by", "session_id", "run_id")}
                payload["answers"] = answers
                request = envelope("user.input.resolve.request", payload)
                request["run_id"] = asked["run_id"]
                return {"session_id": "s", "request": request}

            wrong = hub.ask("resolve", resolution([{"question_id": "env", "selected_option_ids": ["staging"]}]))
            check("an unoffered option is refused", wrong["ok"] is False, wrong)
            good = hub.ask("resolve", resolution([{"question_id": "env", "selected_option_ids": ["prod"]}]))
            check("a valid answer is accepted", good["ok"] is True, good)
            events = hub.until(event("run.completed"))
            kinds = [line["envelope"]["type"] for line in events if "envelope" in line]
            check("resolved then call completed", "user.input.resolved" in kinds and "action.call.completed" in kinds, kinds)
            results = [m for m in told[-1]["messages"] if m.get("role") == "tool"]
            content = results[-1]["content"] if results else None
            if isinstance(content, list):
                content = "".join(part.get("text", "") for part in content)
            expected = '[{"question_id":"env","selected_option_ids":["prod"]}]'
            check("the model receives the answers", content == expected, content)
            with open(os.path.join(args.output_dir, "model-requests.json"), "w") as f:
                json.dump(told, f, indent=1)
        finally:
            hub.close()
            server.shutdown()
    print("evidence:", args.output_dir)
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
