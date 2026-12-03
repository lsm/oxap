import hashlib
import json
import pathlib
import subprocess
import sys
import tempfile


def main(binary):
    payload = b"artifact output\n\x00\xff"
    digest = hashlib.sha256(payload).hexdigest()
    with tempfile.TemporaryDirectory() as directory:
        root = pathlib.Path(directory)
        index = root / "index.json"
        blob = root / digest
        reference = {
            "artifact_id": digest,
            "uri": f"makai-artifact://{digest}",
            "mime_type": "application/octet-stream",
            "byte_size": len(payload),
            "sha256": digest,
        }
        created_at = None
        for description in ("", "updated after reopening"):
            result = subprocess.run(
                [binary, str(root), description],
                input=payload,
                capture_output=True,
                env={"NODE_ENV": "test"},
                timeout=10,
            )
            print(f"artifact writer exit={result.returncode}", flush=True)
            if result.returncode:
                sys.stderr.buffer.write(result.stderr)
                result.check_returncode()
            expected_ref = dict(reference)
            if description:
                expected_ref["description"] = description
            assert json.loads(result.stdout) == expected_ref, result.stdout
            assert blob.read_bytes() == payload
            rows = json.loads(index.read_bytes())
            assert len(rows) == 1, rows
            row = rows[0]
            if created_at is None:
                created_at = row["created_at_ms"]
                blob.write_bytes(payload + b"unexpected suffix")
            assert row["created_at_ms"] == created_at
            assert row["last_accessed_ms"] >= created_at
            expected_row = {key: value for key, value in expected_ref.items() if key != "uri"}
            expected_row["created_at_ms"] = created_at
            expected_row["last_accessed_ms"] = row["last_accessed_ms"]
            assert row == expected_row, row
            assert {path.name for path in root.iterdir()} == {"index.json", digest}
            print(f"artifact bytes={len(payload)} index entries={len(rows)}")


if __name__ == "__main__":
    main(sys.argv[1])
