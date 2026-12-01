"""Rewrite OAP 0.1 envelopes to the oxap 0.2 wire (Decision 0070).

Rewrites the protocol member, the profile prefix, the version member of the
same envelope, and the protocol_version and protocol_versions members that
negotiate it. Native frames in fixtures/adapters corpora (native.jsonl, and the
"frame" lines of conversation.json) and prose directories, which keep the
retired identity on purpose, are never touched.

    python3 scripts/rewrite-oxap-wire.py            # list files to rewrite, exit 1 if any
    python3 scripts/rewrite-oxap-wire.py --write    # rewrite them
"""

import argparse
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OLD = "open-agent-protocol"
SKIP_DIRS = ("research/", "decisions/", "drafts/", "docs/", "site/")
NATIVE_FRAME = re.compile(r'^\s*"frame"\s*:')
PROFILE = re.compile(re.escape(OLD) + r"\.(agent-control-core|model-provider-core)\b")
PROTOCOL = re.compile(r'(\\?"protocol\\?"\s*:\s*\\?")' + re.escape(OLD) + r'(\\?")')
VERSION = re.compile(r'(\\?"version\\?"\s*:\s*\\?")0\.1(\\?")')
NEGOTIATED = re.compile(r'(\\?"protocol_version\\?"\s*:\s*\\?")0\.1(\\?")')
NEGOTIABLE = re.compile(r'(\\?"protocol_versions\\?"\s*:\s*\[)([^\]]*)\]')
LISTED = re.compile(r'(\\?")0\.1(\\?")')


def in_scope(path):
    if path.startswith(SKIP_DIRS) or path.endswith(".md") or path == "scripts/rewrite-oxap-wire.py":
        return False
    return not (path.startswith("fixtures/adapters/") and path.endswith("/native.jsonl"))


def enclosing_object(text, at):
    depth, start = 0, -1
    for i in range(at, -1, -1):
        if text[i] == "}":
            depth += 1
        elif text[i] == "{":
            if depth == 0:
                start = i
                break
            depth -= 1
    if start < 0:
        return None
    depth = 0
    for i in range(start, len(text)):
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                return start, i + 1
    return start, len(text)


def top_level_versions(text, start, end):
    depth = 0
    for i in range(start, end):
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
        elif depth == 1:
            match = VERSION.match(text, i)
            if match:
                yield match


def rewrite(text):
    lines = text.splitlines(True)
    if not any(NATIVE_FRAME.match(line) for line in lines):
        return rewrite_envelopes(text)
    return "".join(line if NATIVE_FRAME.match(line) else rewrite_envelopes(line) for line in lines)


def rewrite_envelopes(text):
    edits = []
    for match in PROTOCOL.finditer(text):
        edits.append((match.start(), match.end(), f"{match.group(1)}oxap{match.group(2)}"))
        span = enclosing_object(text, match.start())
        if span:
            for version in top_level_versions(text, *span):
                edits.append((version.start(), version.end(), f"{version.group(1)}0.2{version.group(2)}"))
    for start, end, replacement in sorted(set(edits), reverse=True):
        text = text[:start] + replacement + text[end:]
    text = NEGOTIATED.sub(r"\g<1>0.2\2", text)
    text = NEGOTIABLE.sub(lambda m: m.group(1) + LISTED.sub(r"\g<1>0.2\2", m.group(2)) + "]", text)
    return PROFILE.sub(r"oxap.\1", text)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    listed = subprocess.run(["git", "grep", "-l", OLD], cwd=ROOT, capture_output=True, text=True).stdout.split()
    changed = []
    for path in filter(in_scope, listed):
        before = (ROOT / path).read_text()
        after = rewrite(before)
        if after != before:
            changed.append(path)
            if args.write:
                (ROOT / path).write_text(after)
    for path in changed:
        print(path)
    print(f"{'rewrote' if args.write else 'would rewrite'} {len(changed)} file(s)", file=sys.stderr)
    return 0 if args.write or not changed else 1


if __name__ == "__main__":
    sys.exit(main())
