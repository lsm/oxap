import json
import queue
import runpy
import subprocess
import sys
from contextlib import suppress
from pathlib import Path

fixture = runpy.run_path(Path(__file__).with_name("harness-delivery.py"))
handler = fixture["Fixture"]
original_post = handler.do_POST
native_session = fixture["OPENCODE_SESSION"]
frames = queue.Queue()
delivery = []


def get(self):
    assert self.path == "/api/event"
    self.send_response(200)
    self.send_header("Content-Type", "text/event-stream")
    self.end_headers()
    self.event({"id": "evt_connected", "type": "server.connected", "data": {}})
    with suppress(BrokenPipeError, ConnectionResetError):
        for seq in range(1, 5):
            kind, fields = frames.get(timeout=5)
            self.event({
                "id": f"evt_{seq}",
                "type": f"session.{kind}",
                "durable": {"aggregateID": native_session, "seq": seq, "version": 1},
                "data": {"sessionID": native_session, **fields},
            })
        self.server.finished.wait(5)


def post(self):
    if not self.path.endswith("/prompt"):
        return original_post(self)
    prompt = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
    delivery.append(prompt["delivery"])
    self.send_json({"data": {
        "id": prompt["id"], "sessionID": native_session, "type": "user",
        "delivery": prompt["delivery"],
    }})
    if len(delivery) == 2:
        frames.put(("execution.succeeded", {}))
    frames.put(("inbox.delivered", {"inboxID": prompt["id"]}))
    if len(delivery) == 2:
        frames.put(("execution.succeeded", {}))


if __name__ == "__main__":
    handler.do_GET = get
    handler.do_POST = post
    with fixture["fake_http"]() as endpoint:
        subprocess.run([sys.argv[1], endpoint, "queue"], timeout=10, check=True)
    assert delivery == ["steer", "queue"], delivery
    print("native deliveries=steer,queue")
