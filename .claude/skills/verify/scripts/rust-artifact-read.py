import hashlib
import json
import pathlib
import subprocess
import sys
import tempfile


def row(payload, mime, accessed):
    digest = hashlib.sha256(payload).hexdigest()
    return {
        "artifact_id": digest,
        "mime_type": mime,
        "byte_size": len(payload),
        "sha256": digest,
        "created_at_ms": 1,
        "last_accessed_ms": accessed,
    }


def main(binary):
    payload = b"artifact output\n\x00\xff"
    target = row(payload, "application/octet-stream", 2)
    other = row(b"other", "text/plain", 3)
    digest = target["artifact_id"]
    prefix = digest[:8]

    with tempfile.TemporaryDirectory() as directory:
        root = pathlib.Path(directory)
        index = root / "index.json"
        blob = root / digest
        index.write_text(json.dumps([other, target]))
        (root / other["artifact_id"]).write_bytes(b"other")

        def run(*args, error=None):
            result = subprocess.run(
                [binary, str(root), *args],
                capture_output=True,
                env={"NODE_ENV": "test"},
                timeout=10,
            )
            print(f"artifact {args[0]} exit={result.returncode}", flush=True)
            if error:
                assert result.returncode == 1, result
                assert error.encode() in result.stderr, result.stderr
                print(error)
                return
            if result.returncode:
                sys.stderr.buffer.write(result.stderr)
                result.check_returncode()
            return json.loads(result.stdout)

        run("read", digest, error="ArtifactNotFound")
        for damaged in (b"", b"x" * len(payload), payload + b"extra"):
            blob.write_bytes(damaged)
            run("read", digest, error="ArtifactCorrupt")
        assert json.loads(index.read_text()) == [other, target]

        blob.write_bytes(payload)
        result = run("read", digest)
        assert bytes(result["content"]) == payload, result
        assert result["reference"] == {
            "artifact_id": digest,
            "uri": f"makai-artifact://{digest}",
            "mime_type": target["mime_type"],
            "byte_size": len(payload),
            "sha256": digest,
        }, result
        rows = run("list")
        assert len(rows) == 2 and rows[0] == other, rows
        assert rows[1]["last_accessed_ms"] > target["last_accessed_ms"], rows
        target["last_accessed_ms"] = rows[1]["last_accessed_ms"]
        assert rows[1] == target, rows

        matching = run("list", target["mime_type"], prefix)
        mismatched = run("list", other["mime_type"], prefix)
        assert matching == [target], matching
        assert mismatched == [], mismatched
        assert json.loads(index.read_text()) == rows
        print(
            f"artifact bytes={len(payload)} entries={len(rows)} "
            f"matching={len(matching)} mismatched={len(mismatched)}"
        )


if __name__ == "__main__":
    main(sys.argv[1])
