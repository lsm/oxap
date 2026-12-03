import hashlib
import json
import pathlib
import subprocess
import sys
import tempfile


def seed(root, artifacts):
    root.mkdir(parents=True)
    rows = []
    for payload, timestamp in artifacts:
        digest = hashlib.sha256(payload).hexdigest()
        (root / digest).write_bytes(payload)
        rows.append({
            "artifact_id": digest,
            "sha256": digest,
            "mime_type": "text/plain",
            "byte_size": len(payload),
            "created_at_ms": timestamp,
            "last_accessed_ms": timestamp,
        })
    (root / "index.json").write_text(json.dumps(rows))
    return rows


def main(binary):
    with tempfile.TemporaryDirectory() as directory:
        scratch = pathlib.Path(directory)
        home = scratch / "home"
        default = home / ".oxap" / "artifacts"
        oldest, expired, boundary = seed(default, [(b"oldest", 1), (b"aged", 9), (b"kept", 10)])

        def run(cwd, *args, error=None):
            result = subprocess.run(
                [binary, *args],
                cwd=cwd,
                capture_output=True,
                env={"HOME": str(home), "NODE_ENV": "test"},
                timeout=10,
            )
            if error:
                assert result.returncode == 1, result
                assert error.encode() in result.stderr, result.stderr
                print(f"artifact {' '.join(args)} exit={result.returncode} error={error}", flush=True)
                return None
            if result.returncode:
                sys.stderr.buffer.write(result.stderr)
                result.check_returncode()
            rows = json.loads(result.stdout)
            print(f"artifact {args[2] if len(args) > 2 else 'open'} exit=0 entries={len(rows)}", flush=True)
            return rows

        assert run(scratch, "home", "8") == [expired, boundary]
        assert not (default / oldest["artifact_id"]).exists()
        assert run(scratch, "home", "-", "expire", "10", "20") == [boundary]
        assert not (default / expired["artifact_id"]).exists()
        run(scratch, "home", "4", "write", "large", error="ArtifactTooLarge")
        assert (default / boundary["artifact_id"]).read_bytes() == b"kept"
        assert not (default / hashlib.sha256(b"large").hexdigest()).exists()

        explicit = scratch / "explicit"
        rows = run(scratch, str(explicit), "4", "write", "new")
        assert explicit.is_dir() and len(rows) == 1
        current = scratch / "in-place"
        before, = seed(current, [(b"kept", 1)])
        written, = run(current, ".", "4", "write", "new")
        assert written["artifact_id"] == rows[0]["artifact_id"]
        assert not (current / before["artifact_id"]).exists()
        reopened = run(current, ".", "-")
        assert len(reopened) == 1 and reopened[0]["artifact_id"] == rows[0]["artifact_id"]
        assert (current / reopened[0]["artifact_id"]).read_bytes() == b"new"
        assert run(scratch, "home", "-") == [boundary]
        print("artifact age boundary, size eviction, write rejection and all three store roots verified")


if __name__ == "__main__":
    main(str(pathlib.Path(sys.argv[1]).resolve()))
