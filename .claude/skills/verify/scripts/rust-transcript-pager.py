#!/usr/bin/env python3
"""Page the same transcript through Go's and Rust's shared pagers and require identical pages."""
import argparse
import os
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[4]
FIXTURES = Path(__file__).with_name("fixtures")


def rust_pages(output):
    (output / "rust/src").mkdir(parents=True)
    project = '[package]\nname = "transcript-pager"\nversion = "0.0.0"\nedition = "2021"\n\n[dependencies]\n'
    for crate in ("adapter", "protocol"):
        project += f'oxap-{crate} = {{ path = "{ROOT / "rust" / crate}" }}\n'
    project += 'serde_json = "1"\n\n[workspace]\n'
    (output / "rust/Cargo.toml").write_text(project)
    shutil.copyfile(ROOT / "rust/Cargo.lock", output / "rust/Cargo.lock")
    shutil.copyfile(FIXTURES / "rust-transcript-pager.rs", output / "rust/src/main.rs")
    target = Path(os.environ.get("CARGO_TARGET_DIR", output / "target")).resolve()
    ran = subprocess.run(["cargo", "run", "-q", "--offline", "--target-dir", str(target)], cwd=output / "rust",
                         capture_output=True, text=True, timeout=900)
    (output / "rust.log").write_text(ran.stderr)
    ran.check_returncode()
    return ran.stdout


def go_pages(output):
    (output / "go").mkdir()
    shutil.copyfile(FIXTURES / "rust-transcript-pager.go", output / "go/main.go")
    ran = subprocess.run(["go", "run", str(output / "go/main.go")], cwd=ROOT, capture_output=True, text=True,
                         timeout=600)
    (output / "go.log").write_text(ran.stderr)
    ran.check_returncode()
    return ran.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", required=True)
    output = Path(parser.parse_args().output_dir).resolve()
    output.mkdir(parents=True, exist_ok=False)
    go, rust = go_pages(output), rust_pages(output)
    (output / "go.jsonl").write_text(go)
    (output / "rust.jsonl").write_text(rust)
    assert len(go.splitlines()) == 5, "Go printed no pages; see go.log"
    assert go == rust, "the pages differ; compare go.jsonl and rust.jsonl"
    print(f"PASS: Go and Rust paged the transcript into {len(go.splitlines())} identical pages")


if __name__ == "__main__":
    main()
