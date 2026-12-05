#!/usr/bin/env bash
set -euo pipefail

: "${OXAP_ZIG_BIN:?set OXAP_ZIG_BIN to the built Zig endpoint}"
: "${OXAP_RUST_HUB_BIN:?set OXAP_RUST_HUB_BIN to the built Rust endpoint}"

log=$(mktemp)
trap 'rm -- "$log"' EXIT
go test ./go/cmd/goxap -run '^TestBackendsMatchOxap$' -count=1 -v | tee "$log"

fixtures=(acp claude codex deepseek deepseek-switch hermes memory opencode pi-two-open-calls)
compared=0
for fixture in "${fixtures[@]}"; do
    if ! grep -Eq "^ +--- PASS: TestBackendsMatchOxap/$fixture/rust " "$log"; then
        printf 'Missing Rust comparison for %s\n' "$fixture" >&2
        continue
    fi
    compared=$((compared + 1))
done
printf 'Three-way fixture passes: %d/%d\n' "$compared" "${#fixtures[@]}"
test "$compared" -eq "${#fixtures[@]}"
