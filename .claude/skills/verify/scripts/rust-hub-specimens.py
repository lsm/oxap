#!/usr/bin/env python3
"""Ask oap-rust-hub serve provider --stdio for specimens, with and without
--specimens, and require the frames drafts/provider-stdio.md specifies.

Usage: rust-hub-specimens.py /absolute/path/to/oap-rust-hub [--without-grant-channel]
"""
import argparse
import json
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


def ask(binary, flags, ask_grant=False):
    request = json.dumps({"control": "specimen", "id": "s1"}) + "\n"
    sync = json.dumps({"protocol": "oxap", "version": "0.2",
                       "profile": "oxap.model-provider-core",
                       "type": "inference.sync.request", "id": "y1",
                       "inference_id": "specimen-inference", "payload": {}}) + "\n"
    frames = request + sync
    if ask_grant:
        frames += json.dumps({"protocol": "oxap", "version": "0.2",
                              "profile": "oxap.model-provider-core",
                              "type": "provider.credential.grant.request", "id": "g1",
                              "payload": {"provider_id": "deepseek", "nonce": "fixture"}}) + "\n"
    with tempfile.TemporaryDirectory(prefix="rust-hub-specimens.") as home:
        env = {"PATH": "/usr/bin:/bin", "HOME": home, "NODE_ENV": "test",
               "OXAP_KEYCHAIN_SERVICE": f"rust-hub-specimens-{uuid.uuid4()}"}
        done = subprocess.run([binary, "serve", "provider", "--stdio", *flags],
                              env=env, input=frames.encode(), capture_output=True, timeout=20)
    lines = [json.loads(line) for line in done.stdout.decode().splitlines() if line]
    return done.returncode, lines


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("--without-grant-channel", action="store_true")
    args = parser.parse_args()
    excluded = [] if args.without_grant_channel else EXCLUDED
    failures = 0

    code, lines = ask(args.binary, ["--specimens"])
    accepted = lines[0] if lines else {}
    kinds = [line.get("type") for line in lines[1:1 + len(TYPES)]]
    late = lines[1 + len(TYPES)] if len(lines) > len(TYPES) + 1 else {}
    print(f"with --specimens: exit={code} lines={len(lines)} "
          f"accepted={accepted.get('control')} id={accepted.get('id')} "
          f"types_announced={accepted.get('types') == TYPES} "
          f"excluded={accepted.get('excluded')}")
    print(f"  specimens in announced order={kinds == TYPES} "
          f"sync after={late.get('in_reply_to')} payload={late.get('payload')}")
    failures += code != 0
    failures += accepted != {"control": "specimen.accepted", "id": "s1",
                             "types": TYPES, "excluded": excluded}
    failures += kinds != TYPES
    failures += late.get("in_reply_to") != "y1" or late.get("payload") != {}
    failures += len(lines) != len(TYPES) + 2

    code, lines = ask(args.binary, [], ask_grant=args.without_grant_channel)
    refused = lines[0] if lines else {}
    print(f"without --specimens: exit={code} lines={len(lines)} "
          f"control={refused.get('control')} code={refused.get('code')}")
    failures += code != 0
    failures += refused.get("control") != "specimen.error"
    failures += refused.get("code") != "unsupported"
    if args.without_grant_channel:
        grant = lines[2] if len(lines) == 3 else {}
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
