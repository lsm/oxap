import argparse
import json
from pathlib import Path
import runpy
import tempfile

scripts = Path(__file__).resolve().parent
wire = runpy.run_path(scripts / "rust-run-withdraw.py")
native = runpy.run_path(scripts / "harness-delivery.py")
handler = native["Fixture"]
original_post = handler.do_POST
session = native["SESSION"]
native_session = native["OPENCODE_SESSION"]


def post(self):
    if self.path != f"/api/session/{native_session}/prompt":
        return original_post(self)
    prompt = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
    self.send_json({"data": {"id": prompt["id"], "sessionID": native_session,
                             "type": "user", "delivery": prompt["delivery"]}})
    if prompt["delivery"] == "steer":
        self.server.events.append({
            "id": "evt_delivered", "type": "session.inbox.delivered",
            "durable": {"aggregateID": native_session, "seq": 1, "version": 1},
            "data": {"sessionID": native_session, "inboxID": prompt["id"]},
        })
        self.server.prompt.set()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--hub", required=True, type=Path)
    args = parser.parse_args()
    handler.do_POST = post
    with tempfile.TemporaryDirectory(prefix="opencode-queue-owner-") as directory, native["fake_http"]() as endpoint:
        root = Path(directory)
        history = root / "sessions.jsonl"
        runs = root / "sessions.jsonl.runs"
        config = root / "registry.json"
        config.write_text(json.dumps(native["configuration"](root, "opencode", endpoint)))
        command = [str(args.hub.resolve()), "serve", "--stdio",
                   "--config", str(config), "--session-history", str(history)]
        hub = wire["Hub"](command, root)
        envelope = native["envelope"]
        try:
            opened = hub.call("open", adapter="opencode", request=envelope("session.open.request"))
            assert opened.get("ok"), opened
            subscribed = hub.call("events", session_id=session)
            assert subscribed.get("ok"), subscribed

            def submit(delivery):
                return hub.call("submit", session_id=session, request=envelope(
                    "session.message.submit.request", delivery=delivery,
                    messages=[{"role": "user", "content": delivery}]))

            started = submit("auto")
            assert started.get("ok"), started
            hub.event("run.started", started["result"]["payload"]["run_id"])
            queued = submit("queue")
            assert queued.get("ok") and queued["result"]["payload"]["admission"] == "queued", queued
            run = queued["result"]["payload"]["run_id"]
            record = next(item for item in wire["records"](runs)
                          if item["action"] == "admitted" and item["run_id"] == run)
            stopped = hub.call("shutdown", request={"mode": "graceful"})
            assert stopped.get("ok") and stopped["result"]["outcome"] == "draining", stopped
            assert not stopped["result"].get("held") and not stopped["result"].get("lost"), stopped
            forced = hub.call("shutdown", request={"mode": "force"})
            assert forced.get("ok"), forced
        finally:
            code = hub.stop()
        print(f"hub exit={code}, queued=1, recoverable prompt={bool(record.get('request'))}")
        assert code == 0
        assert not record.get("request"), "the hub saved a prompt already queued in OpenCode"
        hub = wire["Hub"](command, root)
        try:
            refused = hub.call("open", adapter="opencode", request=envelope(
                "session.open.request", reopen=True, withdraw_held=[run]))
            error = refused.get("error", {})
            assert error.get("code") == "unsupported_feature", refused
            assert error.get("details", {}).get("feature") == "session.open.reopen", refused
        finally:
            code = hub.stop()
        print(f"restart exit={code}, native withdrawal={error['code']}")
        assert code == 0


if __name__ == "__main__":
    main()
