import argparse
import importlib.util
import json
from pathlib import Path
import re
import tempfile


HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("deepseek_native_resume", HERE / "deepseek-native-resume.py")
resume = importlib.util.module_from_spec(spec)
spec.loader.exec_module(resume)


def first_run(binary, root, label, history):
    config = root / f"{label}.json"
    config.write_text(json.dumps({"agent": {"stdio": "multi_session", "session_history": str(history),
                                            "adapters": {"memory": {"type": "memory"}}}}))
    hub = resume.Hub([str(binary), "serve", "--config", str(config)], root, label)
    try:
        opened = hub.call("open", adapter="memory", request=resume.envelope("session.open.request", {"session_id": "s1"}))
        assert "error" not in opened, opened
        reply = hub.call("submit", session_id="s1", request=resume.envelope("session.message.submit.request", {
            "session_id": "s1", "delivery": "auto", "messages": [{"role": "user", "content": "hello"}]}))
        assert reply.get("ok"), reply
        hub.stop()
        return reply["result"]["payload"]["run_id"]
    finally:
        hub.cleanup()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--hub", required=True, type=Path)
    args = parser.parse_args()
    root = Path(tempfile.mkdtemp(prefix="oap-tagged-ids."))
    (root / "home").mkdir()
    history = root / "history.jsonl"
    binary = args.hub.resolve()
    runs = [first_run(binary, root, label, history) for label in ("first", "second")]
    plain = first_run(binary, root, "plain", "")
    print(f"with history: {runs[0]} then {runs[1]}")
    print(f"without history: {plain}")
    tagged = re.compile(r"run-[0-9a-f]{8}-[0-9]+")
    assert all(tagged.fullmatch(run) for run in runs), runs
    assert runs[0].split("-")[1] != runs[1].split("-")[1], runs
    assert re.fullmatch(r"run-[0-9]+", plain), plain
    print("PASS")


if __name__ == "__main__":
    main()
