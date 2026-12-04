#!/usr/bin/env python3
"""Check that a real projection annotation passes the name gate in a new corpus path."""

import json
import os
from pathlib import Path
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[4]
CORPORA = ROOT / "fixtures/adapters"
MAPPING = CORPORA / "deepseek-harness-dsh-v0.2.2-rc.5-oxap/journal-replay/mapping.json"


def main():
    example = json.loads(MAPPING.read_text())[0]
    with tempfile.TemporaryDirectory(prefix="projection-check-", dir=CORPORA) as directory:
        fixture = Path(directory) / "mapping.json"
        fixture.write_text(json.dumps([example]) + "\n")
        env = {**os.environ, "GIT_INDEX_FILE": str(Path(directory) / "index")}
        subprocess.run(["git", "read-tree", "HEAD"], cwd=ROOT, env=env, check=True)
        subprocess.run(["git", "add", str(fixture)], cwd=ROOT, env=env, check=True)
        subprocess.run(
            ["node", "scripts/check-old-names.mjs", "--base", "HEAD"],
            cwd=ROOT, env=env, check=True,
        )
    print("PASS: new corpus mapping accepted")


if __name__ == "__main__":
    main()
