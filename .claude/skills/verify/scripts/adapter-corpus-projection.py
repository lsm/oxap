#!/usr/bin/env python3
"""Check the name gate on new corpus paths with annotations and copied evidence."""

import json
import os
from pathlib import Path
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[4]
CORPORA = ROOT / "fixtures/adapters"
MAPPING = CORPORA / "deepseek-harness-dsh-v0.2.2-rc.5-oxap/journal-replay/mapping.json"
CAPTURE = CORPORA / "acp-v1.21.2-oxap/cases/session-reopen/native.jsonl"


def main():
    example = json.loads(MAPPING.read_text())[0]
    evidence = CAPTURE.read_bytes()
    with tempfile.TemporaryDirectory(prefix="projection-check-", dir=CORPORA) as directory:
        fixture = Path(directory) / "mapping.json"
        fixture.write_text(json.dumps([example]) + "\n")
        capture = Path(directory) / "native.jsonl"
        capture.write_bytes(evidence)
        env = {**os.environ, "GIT_INDEX_FILE": str(Path(directory) / "index")}
        subprocess.run(["git", "read-tree", "HEAD"], cwd=ROOT, env=env, check=True)
        subprocess.run(["git", "add", str(fixture), str(capture)], cwd=ROOT, env=env, check=True)
        command = ["node", "scripts/check-old-names.mjs", "--base", "HEAD"]
        subprocess.run(command, cwd=ROOT, env=env, check=True)
        capture.write_bytes(evidence + evidence)
        result = subprocess.run(command, cwd=ROOT, env=env, capture_output=True, text=True)
        assert result.returncode == 1 and str(capture.relative_to(ROOT)) in result.stderr, result
    print("PASS: new corpus mapping and exact capture accepted, expanded capture rejected")


if __name__ == "__main__":
    main()
