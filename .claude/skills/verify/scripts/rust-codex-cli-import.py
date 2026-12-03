#!/usr/bin/env python3
import json
import subprocess
import sys
import tempfile
import uuid
from pathlib import Path


REQUEST = json.dumps({
    "protocol": "oxap", "version": "0.2", "profile": "oxap.model-provider-core",
    "type": "inference.create.request", "id": "create",
    "payload": {"model_ref": "openai-codex/openai-responses@fixture",
                "messages": [{"role": "user", "content": "hi"}]},
}) + "\n"
TOKENS = {"tokens": {"access_token": "fixture-access", "refresh_token": "fixture-refresh"}}


def probe(binary, env, root, name, expected):
    result = subprocess.run(
        [binary, "serve", "provider", "--stdio"], input=REQUEST,
        text=True, capture_output=True, env=env, cwd=root, timeout=15,
    )
    replies = result.stdout.splitlines()
    try:
        reply = json.loads(replies[0]) if len(replies) == 1 else {}
        code = reply["payload"]["error"]["code"]
    except (KeyError, TypeError, ValueError):
        code = None
    has_secrets = any(token in result.stdout + result.stderr for token in TOKENS["tokens"].values())
    print(f"{name}: exit={result.returncode} replies={len(replies)} expected_code={code == expected} secrets={has_secrets}")
    return (result.returncode == 0 and code == expected and not has_secrets
            and reply.get("in_reply_to") == "create")


def main(binary):
    with tempfile.TemporaryDirectory(prefix="oap-codex-cli-import-") as directory:
        root = Path(directory)
        home = root / "home"
        home.mkdir()
        default = home / ".codex"
        default.mkdir()
        alternate = root / "codex"
        alternate.mkdir()
        env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "NODE_ENV": "test",
               "OXAP_KEYCHAIN_SERVICE": f"oap-codex-cli-import-{uuid.uuid4()}",
               "OXAP_BASE_URL": "http://127.0.0.1:1"}
        (default / "auth.json").write_text(json.dumps(TOKENS), encoding="utf-8")
        passed = [probe(binary, env, root, "default location", "provider_unavailable")]
        env["CODEX_HOME"] = str(alternate)
        passed.append(probe(binary, env, root, "empty override", "credential_missing"))
        auth = alternate / "auth.json"
        auth.write_text("{", encoding="utf-8")
        passed.append(probe(binary, env, root, "malformed override", "credential_missing"))
        auth.write_text(json.dumps(TOKENS), encoding="utf-8")
        passed.append(probe(binary, env, root, "populated override", "provider_unavailable"))
        persisted = (home / ".oxap").exists()
        print(f"passed={sum(passed)}/{len(passed)} persisted={persisted}")
        return 0 if all(passed) and not persisted else 1


if __name__ == "__main__":
    sys.exit(main(str(Path(sys.argv[1]).resolve())))
