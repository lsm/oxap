import runpy
import subprocess
import sys
from pathlib import Path

fixture = runpy.run_path(Path(__file__).with_name("harness-delivery.py"))
handler = fixture["Fixture"]
reply = handler.send_json


def missing_receipt(self, body):
    if not self.path.endswith("/prompt"):
        reply(self, body)


def foreign_receipt(self, body):
    if self.path.endswith("/prompt"):
        body["data"]["id"] = "msg_foreign"
    reply(self, body)


if __name__ == "__main__":
    for respond, code in (
        (missing_receipt, "opencode_admission_ambiguous"),
        (foreign_receipt, "opencode_foreign_admission"),
    ):
        handler.send_json = respond
        with fixture["fake_http"]() as endpoint:
            subprocess.run([sys.argv[1], endpoint, code], check=True, timeout=10)
