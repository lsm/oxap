#!/bin/bash
set -euo pipefail
script_dir=$(cd "$(dirname "$0")" && pwd)
cd "$script_dir/../../../.."
artifacts=${OXAP_VERIFY_ARTIFACTS:-$(mktemp -d "${TMPDIR:-/tmp}/oxap-verify.XXXXXX")}
if [[ -z ${OXAP_VERIFY_ARTIFACTS:-} ]]; then
    OXAP_VERIFY_ARTIFACTS="$artifacts" bash "$script_dir/check.sh" 2>&1 | tee "$artifacts/check.log"
    exit "${PIPESTATUS[0]}"
fi
printf 'Artifacts: %s\n' "$artifacts"
python=
for candidate in python3 python3.14 python3.13 python3.12 python3.11; do
    if command -v "$candidate" > /dev/null && "$candidate" -c 'import sys; sys.exit(sys.version_info < (3, 11))' 2> /dev/null; then
        python=$(command -v "$candidate")
        break
    fi
done
if [[ -z $python ]]; then
    printf 'The verify scripts need Python 3.11 or newer; python3 is %s and no python3.11 or newer is on PATH.\n' \
        "$(python3 --version 2>&1 || printf 'missing')" >&2
    exit 1
fi
mkdir -p "$artifacts/python"
ln -sf "$python" "$artifacts/python/python3"
export PATH="$artifacts/python:$PATH"
printf 'Python: %s\n' "$python"
run() {
    printf '\nRUN:'
    printf ' %q' "$@"
    printf '\n'
    local code=0
    "$@" || code=$?
    printf 'EXIT: %s\n' "$code"
    return "$code"
}
run go version
run zig version
run rustc --version
run cargo --version
run python3 .claude/skills/verify/scripts/go-usage.py --output-dir "$artifacts/go-usage"
run go test ./go/validation
run go test ./go/protocol
(
    cd rust
    run cargo test -p oxap-validation --test manifest
    run cargo test -p oxap-protocol --test payloads
    run cargo fmt --check
    run cargo clippy --all-targets --all-features -- -D warnings
    run cargo run -p nocomment -- --check
)
run zig build --build-file zig/build.zig -Doptimize=ReleaseSafe
run zig build --build-file zig/build.zig test-unit-validation -Doptimize=ReleaseSafe
run zig build --build-file zig/build.zig test-unit-reactor -Doptimize=ReleaseSafe
mkdir -p "$artifacts/hub-budget-home"
run env HOME="$artifacts/hub-budget-home" GOCACHE="$(go env GOCACHE)" GOPATH="$(go env GOPATH)" \
    NODE_ENV=test OXAP_ZIG_BIN="$PWD/zig/zig-out/bin/oxap" \
    go test ./go/cmd/goxap -run '^TestHubStdioBudgetsTheRawRequestMember$' -count=1 -v
run go run ./go/tools/nocomment --check
run node scripts/check-no-comments.mjs --check
run ./scripts/check-zig-patterns.sh
run ./scripts/check-no-test-litter.sh
run python3 .claude/skills/verify/scripts/acp-permission-publication.py --output-dir "$artifacts/acp-permission-publication"
run python3 .claude/skills/verify/scripts/stdio-overflow.py --output-dir "$artifacts/stdio-overflow"
run python3 .claude/skills/verify/scripts/sdk-command-result.py --output-dir "$artifacts/sdk-command"
run python3 .claude/skills/verify/scripts/python-sdk-usage.py --output-dir "$artifacts/python-sdk-usage"
run python3 .claude/skills/verify/scripts/python-sdk-negative-zero.py --output-dir "$artifacts/python-sdk-negative-zero"
run python3 .claude/skills/verify/scripts/rust-sdk-usage.py --output-dir "$artifacts/rust-sdk-usage"
run python3 .claude/skills/verify/scripts/go-sdk-usage.py --output-dir "$artifacts/go-sdk-usage"
run python3 .claude/skills/verify/scripts/ts-sdk-usage.py --output-dir "$artifacts/ts-sdk-usage"
run python3 .claude/skills/verify/scripts/usage-count-validation.py --output-dir "$artifacts/usage-count-validation"
run ./zig/zig-out/bin/oxap validate fixtures/valid/core-completed.json
run ./zig/zig-out/bin/oxap validate fixtures/valid/permission-resolved-in-the-refresh-window.json
run ./zig/zig-out/bin/oxap validate fixtures/valid/user-input-resolved-in-the-refresh-window.json
run python3 .claude/skills/verify/scripts/redelivery-wire.py --output-dir "$artifacts/redelivery-wire"
run python3 .claude/skills/verify/scripts/interaction-binding.py --output-dir "$artifacts/interaction-binding"
run python3 .claude/skills/verify/scripts/requester-identity.py --output-dir "$artifacts/requester-identity"
run python3 .claude/skills/verify/scripts/terminal-capture.py --output-dir "$artifacts/terminal-capture"
run python3 .claude/skills/verify/scripts/rust-deferred-captures.py --output-dir "$artifacts/rust-deferred-captures"
run python3 .claude/skills/verify/scripts/rust-snapshot-listing.py --output-dir "$artifacts/rust-snapshot-listing"
run python3 .claude/skills/verify/scripts/rust-reopen.py --output-dir "$artifacts/rust-reopen"
run python3 .claude/skills/verify/scripts/rust-refresh-window.py --output-dir "$artifacts/rust-refresh"
run python3 .claude/skills/verify/scripts/capability-refresh-revision.py --output-dir "$artifacts/capability-refresh-revision"
run python3 .claude/skills/verify/scripts/rust-control-tools.py --output-dir "$artifacts/rust-control"
run python3 .claude/skills/verify/scripts/rust-memory-trace.py --output-dir "$artifacts/rust-memory"
run python3 .claude/skills/verify/scripts/rust-provider-parity.py --output-dir "$artifacts/rust-provider"
run python3 .claude/skills/verify/scripts/rust-steer-parity.py --output-dir "$artifacts/rust-steer"
run python3 .claude/skills/verify/scripts/rust-go-parity.py --output-dir "$artifacts/rust-go"
printf '\nRUN: oxap validate fixtures/schema-invalid/missing-envelope-id.json (expect exit 1, schema_invalid)\n'
set +e
./zig/zig-out/bin/oxap validate fixtures/schema-invalid/missing-envelope-id.json > "$artifacts/invalid.txt" 2>&1
code=$?
set -e
cat "$artifacts/invalid.txt"
printf 'EXIT: %s\n' "$code"
test "$code" -eq 1
grep -q schema_invalid "$artifacts/invalid.txt"
run python3 .claude/skills/verify/scripts/mac-smoke.py --output-dir "$artifacts/pty"
printf '\nPASS: complete local baseline; live provider calls unverified.\n'
