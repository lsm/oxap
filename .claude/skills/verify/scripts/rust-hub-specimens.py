#!/usr/bin/env python3
"""Ask oxap-rust-hub serve provider --stdio for specimens, with and without
--specimens, and require the frames drafts/provider-stdio.md specifies.

Usage: rust-hub-specimens.py RUST_HUB [--zig OXAP] [--without-grant-channel]
"""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import uuid

TYPES = [
    "provider.describe.response",
    "provider.models.list.response",
    "inference.create.response",
    "inference.started",
    "inference.part.started",
    "inference.part.delta",
    "inference.part.ended",
    "inference.completed",
    "inference.failed",
    "inference.cancel.response",
    "inference.sync.response",
    "error",
]

EXCLUDED = [
    "provider.credential.grant.channel",
    "provider.credential.grant.response",
]


def ask(binary, enabled, ask_grant=False, zig=False):
    request = json.dumps({"control": "specimen", "id": "s1"}) + "\n"
    sync = json.dumps({"protocol": "oxap", "version": "0.2",
                       "profile": "oxap.model-provider-core",
                       "type": "inference.sync.request", "id": "y1",
                       "inference_id": "specimen-inference", "payload": {}}) + "\n"
    invalid = json.dumps({"protocol": "oxap", "version": "99.0",
                          "profile": "oxap.model-provider-core",
                          "type": "provider.describe.request", "id": "v1",
                          "payload": {}}) + "\n"
    frames = request + sync + invalid
    if ask_grant:
        frames += json.dumps({"protocol": "oxap", "version": "0.2",
                              "profile": "oxap.model-provider-core",
                              "type": "provider.credential.grant.request", "id": "g1",
                              "payload": {"provider_id": "deepseek", "nonce": "fixture"}}) + "\n"
    with tempfile.TemporaryDirectory(prefix="rust-hub-specimens.") as home:
        env = {"PATH": "/usr/bin:/bin", "HOME": home, "NODE_ENV": "test",
               "OXAP_KEYCHAIN_SERVICE": f"rust-hub-specimens-{uuid.uuid4()}"}
        if zig:
            config = Path(home) / "service.json"
            config.write_text(json.dumps({"provider": {"stdio": "raw", "specimens": enabled}}))
            command = [binary, "serve", "--config", str(config)]
        else:
            command = [binary, "serve", "provider", "--stdio"]
            if enabled:
                command.append("--specimens")
        done = subprocess.run(command,
                              env=env, input=frames.encode(), capture_output=True, timeout=20)
        if done.returncode != 0:
            print(done.stderr.decode(), file=sys.stderr)
    lines = [json.loads(line) for line in done.stdout.decode().splitlines() if line]
    return done.returncode, lines


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("--zig")
    parser.add_argument("--without-grant-channel", action="store_true")
    args = parser.parse_args()
    failures = 0

    for binary, zig in [(args.binary, False), (args.zig, True)]:
        if not binary:
            continue
        label = "Zig" if zig else "Rust"
        ask_grant = args.without_grant_channel and not zig
        excluded = [] if ask_grant else EXCLUDED
        code, lines = ask(binary, True, zig=zig)
        accepted = lines[0] if lines else {}
        kinds = [line.get("type") for line in lines[1:1 + len(TYPES)]]
        tail = lines[len(TYPES) + 1:]
        print(f"{label} enabled: exit={code} lines={len(lines)} "
              f"control={accepted.get('control')} id={accepted.get('id')} kinds={len(kinds)} "
              f"next={[(line.get('control'), line.get('in_reply_to')) for line in tail]}")
        failures += code != 0
        failures += accepted != {"control": "specimen.accepted", "id": "s1",
                                 "types": TYPES, "excluded": excluded}
        failures += kinds != TYPES
        failures += len(tail) != 2
        if len(tail) == 2:
            sync, mismatch = tail
            failures += (sync.get("type"), sync.get("in_reply_to"), sync.get("payload")) != (
                "inference.sync.response", "y1", {})
            failures += (mismatch.get("type"), mismatch.get("in_reply_to"),
                         mismatch.get("payload", {}).get("error", {}).get("code")) != (
                "error", "v1", "unsupported_version")
            if args.zig:
                trace_frames = [frame for frame in lines[1:1 + len(TYPES)]
                                if frame.get("type") != "inference.failed"]
                trace_frames.append(mismatch)
                with tempfile.TemporaryDirectory(prefix="provider-errors.") as work:
                    trace = Path(work) / "errors.json"
                    trace.write_text(json.dumps(trace_frames))
                    checked = subprocess.run([args.zig, "validate", "--format=json", str(trace)],
                                             capture_output=True, text=True, timeout=20)
                print(f"{label} validator for specimen stream and live error: exit={checked.returncode}")
                if checked.returncode != 0:
                    print(checked.stdout, checked.stderr)
                failures += checked.returncode != 0

        code, lines = ask(binary, False, ask_grant=ask_grant, zig=zig)
        refused = lines[0] if lines else {}
        print(f"{label} disabled: exit={code} lines={len(lines)} "
              f"control={refused.get('control')} id={refused.get('id')} code={refused.get('code')}")
        failures += code != 0
        failures += set(refused) != {"control", "id", "code", "message"}
        failures += (refused.get("control"), refused.get("id"), refused.get("code")) != (
            "specimen.error", "s1", "unsupported")
        failures += not isinstance(refused.get("message"), str) or not refused["message"]
        if ask_grant:
            grant = lines[3] if len(lines) == 4 else {}
            payload = grant.get("payload", {})
            grant_code = payload.get("error", {}).get("code")
            refused_grant = (grant.get("type") == "provider.credential.grant.response"
                             and grant.get("in_reply_to") == "g1"
                             and payload.get("accepted") is False
                             and grant_code == "unsupported_feature")
            print(f"grant refused without a channel={refused_grant} code={grant_code}")
            failures += not refused_grant

    print(f"failures={failures}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
