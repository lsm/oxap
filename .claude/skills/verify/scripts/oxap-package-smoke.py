#!/usr/bin/env python3
"""Unpacks a release archive and runs the 0.2 journeys against the oxap it
carries, so the archive a user downloads is what passes them.
Usage: oxap-package-smoke.py <oxap-VERSION-PLATFORM.tar.gz>."""
import os
import pathlib
import subprocess
import sys
import tarfile
import tempfile

SCRIPTS = pathlib.Path(__file__).resolve().parent
JOURNEYS = [
    ("two-adapter Agent Service and raw Agent selection", "service-config.py"),
    ("interleaved raw Agent and Provider requests", "serve-config.py"),
    ("Zig hub skill catalogs over stdio and HTTP", "zig-hub-skills.py"),
    ("retired launch forms refused", "retired-hub-forms.py"),
    ("OXAP_* settings only and old-state diagnosis", "oxap-state-env.py"),
]


def main():
    archive = pathlib.Path(sys.argv[1]).resolve()
    failures = 0
    with tempfile.TemporaryDirectory(prefix="oxap-package-smoke-") as work:
        with tarfile.open(archive) as tar:
            members = tar.getnames()
            tar.extractall(work, filter="data")
        alone = members == ["oxap"]
        failures += not alone
        print(f"{'PASS' if alone else 'FAIL'}: {archive.name} holds {members}")
        binary = pathlib.Path(work) / "oxap"
        environment = dict(os.environ, NODE_ENV="test")
        for title, script in JOURNEYS:
            done = subprocess.run([sys.executable, str(SCRIPTS / script), str(binary)], env=environment, timeout=600)
            failures += done.returncode != 0
            print(f"{'PASS' if done.returncode == 0 else 'FAIL'}: {title} ({script}) exit={done.returncode}", flush=True)
    print(f"{failures} failure(s)")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
