#!/usr/bin/env python3
"""Packages an installed oxap the way release-binaries does and runs the
unpacked copy, to show the 0.2 install and archive carry only `oxap` and
that no invocation name is special any more.
Usage: oxap-packaging.py <install prefix>, e.g. one made by
`zig build --build-file zig/build.zig install --prefix <dir>`."""
import os
import pathlib
import shutil
import subprocess
import sys
import tarfile
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[4]
EXE = ".exe" if os.name == "nt" else ""
HOME = ""


def run(binary, *args):
    env = {"PATH": os.environ.get("PATH", ""), "HOME": HOME, "NODE_ENV": "test"}
    result = subprocess.run([str(binary), *args], cwd=ROOT, env=env, capture_output=True, text=True, timeout=60)
    return result.returncode, result.stdout, result.stderr


def main():
    bin_dir = pathlib.Path(sys.argv[1]).resolve() / "bin"
    installed = sorted(p.name for p in bin_dir.iterdir())
    print("installed:", installed)
    assert "oxap" + EXE in installed, installed
    assert "oapx" + EXE not in installed, f"the install still carries the oapx alias: {installed}"

    global HOME
    with tempfile.TemporaryDirectory(prefix="oxap-packaging-") as work:
        work = pathlib.Path(work)
        HOME = str(work / "home")
        (work / "home").mkdir()
        archive = work / "oxap.tar.gz"
        with tarfile.open(archive, "w:gz") as tar:
            tar.add(bin_dir / ("oxap" + EXE), arcname="oxap" + EXE)
        with tarfile.open(archive) as tar:
            members = tar.getnames()
            print("archive:", members)
            assert members == ["oxap" + EXE], members
            tar.extractall(work / "unpacked", filter="data")
        packaged = work / "unpacked" / ("oxap" + EXE)

        rc, out, err = run(packaged, "--version")
        print("packaged --version:", rc, out.strip())
        assert rc == 0 and out.startswith("oxap-"), (rc, out, err)
        rc, out, err = run(packaged, "validate", "fixtures/valid/core-completed.json")
        print("packaged validate valid:", rc)
        assert rc == 0, (rc, out, err)
        rc, out, err = run(packaged, "validate", "fixtures/schema-invalid/missing-envelope-id.json")
        print("packaged validate schema-invalid:", rc, "schema_invalid" in out + err)
        assert rc == 1 and "schema_invalid" in out + err, (rc, out, err)

        renamed = work / ("oapx" + EXE)
        shutil.copy2(packaged, renamed)
        for args in (["--version"], ["--help"]):
            want = run(packaged, *args)
            got = run(renamed, *args)
            print("renamed", args[0], "exit", got[0], "deprecated on stderr:", "deprecated" in got[2])
            assert got[0] == want[0] and got[1] == want[1], (args, want, got)
            assert "deprecated" not in got[2], got[2]
    print("PASS")


if __name__ == "__main__":
    main()
