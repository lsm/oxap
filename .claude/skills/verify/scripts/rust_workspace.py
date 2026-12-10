"""Where cargo puts the Rust workspace's build output, and the lock a consumer crate builds against.

Cargo decides the target directory from CARGO_TARGET_DIR or a cargo config, so a script asks
cargo instead of assuming a directory inside rust/. A consumer crate built outside the workspace starts from
the workspace's Cargo.lock, so it compiles the same dependency versions the workspace does.
Run directly, it prints the target directory for shell scripts and journeys.
"""
import json
from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[4]
LOCK = ROOT / "rust/Cargo.lock"


def target_directory():
    metadata = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps", "--offline",
         "--manifest-path", str(ROOT / "rust/Cargo.toml")],
        cwd=ROOT, capture_output=True, text=True, check=True, timeout=120)
    return Path(json.loads(metadata.stdout)["target_directory"])


TARGET = target_directory()


def pin(project):
    shutil.copyfile(LOCK, Path(project) / "Cargo.lock")


if __name__ == "__main__":
    print(TARGET)
