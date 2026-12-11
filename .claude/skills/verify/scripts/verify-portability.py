#!/usr/bin/env python3
"""Check that the verify scripts follow cargo's target directory and the workspace's Cargo.lock."""
import argparse
import json
from pathlib import Path
import re
import runpy
import subprocess

SCRIPTS = Path(__file__).resolve().parent
ROOT = SCRIPTS.parents[3]
SPELLED = re.compile(r"rust/target|[\"']rust[\"'] */ *[\"']target[\"']")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True)
    output = Path(parser.parse_args().output_dir).resolve()
    output.mkdir(parents=True, exist_ok=False)
    spelled = sorted(path.name for path in SCRIPTS.iterdir()
                     if path.suffix in {".py", ".sh"} and path != Path(__file__).resolve() and SPELLED.search(path.read_text()))
    print(f"scripts spelling rust/target: {spelled}", flush=True)
    metadata = subprocess.run(["cargo", "metadata", "--format-version", "1", "--no-deps", "--offline",
                               "--manifest-path", str(ROOT / "rust/Cargo.toml")],
                              cwd=ROOT, capture_output=True, text=True, check=True, timeout=120)
    target = Path(json.loads(metadata.stdout)["target_directory"]).resolve()
    print(f"cargo target directory: {target}", flush=True)
    consumer = Path(runpy.run_path(str(SCRIPTS / "rust-packed-traces.py"))["build_native"](output)).resolve()
    print(f"consumer built: {consumer}", flush=True)
    lock = (output / "native-consumer/Cargo.lock").read_text()
    assert not spelled, spelled
    assert consumer.is_relative_to(target) and consumer.is_file(), (consumer, target)
    workspace = re.search(r'name = "jsonschema"\nversion = "([^"]+)"', (ROOT / "rust/Cargo.lock").read_text())
    built = re.search(r'name = "jsonschema"\nversion = "([^"]+)"', lock)
    assert workspace and built and built[1] == workspace[1], (workspace, built)
    print(f"PASS: consumer built under cargo's target directory with the workspace's jsonschema {built[1]}")


if __name__ == "__main__":
    main()
