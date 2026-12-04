import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path


binary = Path(sys.argv[1]).resolve(strict=True)
with tempfile.TemporaryDirectory() as directory:
    root = Path(directory).resolve()
    workspace = root / "workspace"
    workspace.mkdir()
    env = {"HOME": str(root), "TMPDIR": str(root), "PATH": os.defpath, "NODE_ENV": "test"}

    def shell(command):
        process = subprocess.run(
            [str(binary), str(workspace), command],
            cwd=root,
            env=env,
            capture_output=True,
            text=True,
            timeout=10,
        )
        print(f"shell_result exit={process.returncode}", flush=True)
        process.check_returncode()
        result = json.loads(process.stdout)
        assert not result["is_error"], result
        return result

    inline = shell(
        'set -- "$TMPDIR"/oxap-cwd-*; '
        'if [ "$#" -ne 1 ] || [ ! -d "$1" ]; then exit 1; fi; '
        'printf abc; printf err >&2'
    )
    assert not list(root.glob("oxap-cwd-*"))
    assert inline["text"] == "stdout:\nabc\nstderr:\nerr"
    assert inline["details"]["raw_bytes"] == 6
    assert inline["details"]["exit_code"] == 0
    assert inline["artifacts"] == []
    assert not (root / ".oxap").exists()

    spilled = shell("head -c 40000 /dev/zero | tr '\\0' x")
    details = spilled["details"]
    uri = ".oxap/tool-artifacts/Shell_example_1.txt"
    full = b"stdout:\n" + b"x" * 40000 + b"\nstderr:\n"
    assert spilled["artifacts"] == [
        {"artifact_id": "Shell:example:1", "uri": uri, "byte_size": len(full)}
    ]
    assert details["artifact_path"] == uri and details["compressed"] is True
    assert details["details"]["raw_bytes"] == 40000
    assert details["raw_bytes"] == len(full)
    assert details["returned_bytes"] == len(spilled["text"].encode())
    assert details["saved_bytes"] == len(full) - details["returned_bytes"]
    assert str(root / uri) in spilled["text"]
    assert (root / uri).read_bytes() == full
    print(f"inline artifacts=0, spill artifacts=1, recovered bytes={len(full)}")
