import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile


def seed(root, rows):
    root.mkdir(parents=True, exist_ok=True)
    entries = []
    for payload, accessed in rows:
        digest = hashlib.sha256(payload).hexdigest()
        (root / digest).write_bytes(payload)
        entries.append({
            "artifact_id": digest,
            "mime_type": "application/octet-stream",
            "byte_size": len(payload),
            "sha256": digest,
            "created_at_ms": 0,
            "last_accessed_ms": accessed,
        })
    (root / "index.json").write_text(json.dumps(entries))
    return [entry["artifact_id"] for entry in entries]


def main(binary):
    with tempfile.TemporaryDirectory() as directory:
        home = Path(directory)
        root = home / ".oxap" / "artifacts"

        def run(*args, error=None):
            result = subprocess.run(
                [binary, str(root), *args],
                cwd=home,
                capture_output=True,
                env={"NODE_ENV": "test", "HOME": directory},
                timeout=10,
            )
            print(f"artifact {args[0]} exit={result.returncode}", flush=True)
            if error:
                assert result.returncode == 1, result
                assert error.encode() in result.stderr, result.stderr
                return
            if result.returncode:
                sys.stderr.buffer.write(result.stderr)
                result.check_returncode()
            return json.loads(result.stdout)

        def check(rows, expected):
            assert [row["artifact_id"] for row in rows] == expected, rows
            index = root / "index.json"
            assert json.loads(index.read_text()) == rows
            blobs = {path.name for path in root.iterdir() if path != index}
            assert blobs == set(expected), blobs
            print(f"artifact entries={len(rows)} blobs={len(blobs)}")

        latest, first_tie, second_tie = seed(root, [(b"new", 30), (b"one", 10), (b"two", 10)])
        check(run("configured-list", "6"), [latest, second_tie])
        check(run("list"), [latest, second_tie])
        run("configured-write", "6", "too large", error="ArtifactTooLarge")
        check(run("list"), [latest, second_tie])
        written = run("configured-write", "6", "next")["artifact_id"]
        assert written == hashlib.sha256(b"next").hexdigest()
        run("read", latest, error="ArtifactNotFound")
        run("read", second_tie, error="ArtifactNotFound")
        assert not (root / first_tie).exists()
        assert bytes(run("read", written)["content"]) == b"next"
        check(run("list"), [written])
        (root / written).unlink()

        stale, boundary, future, recent = seed(
            root, [(b"stale", 89), (b"boundary", 90), (b"future", 101), (b"recent", 99)]
        )
        check(run("evict", "-1", "100", "-"), [stale, boundary, future, recent])
        check(run("evict", "10", "100", "12"), [future, recent])
        check(run("list"), [future, recent])
        (root / future).unlink()
        (root / recent).unlink()

        minimum, future = seed(root, [(b"minimum", -(2**63)), (b"future", 2**63 - 1)])
        check(run("evict", "1", str(-(2**63)), "-"), [future])
        assert not (root / minimum).exists()


if __name__ == "__main__":
    main(str(Path(sys.argv[1]).resolve()))
