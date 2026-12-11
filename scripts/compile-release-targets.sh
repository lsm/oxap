#!/usr/bin/env bash
set -euo pipefail

builds=()
for target in "$@"; do
  zig build --build-file zig/build.zig install -Dtarget="$target" -Doptimize=ReleaseSafe --prefix "$RUNNER_TEMP/oxap-$target" &
  builds+=("$!")
done
failed=0
for build in "${builds[@]}"; do
  wait "$build" || failed=1
done
[ "$failed" = 0 ]

for target in "$@"; do
  suffix=""
  [[ "$target" != *-windows ]] || suffix=.exe
  test -f "$RUNNER_TEMP/oxap-$target/bin/oxap$suffix"
  test -z "$(find "$RUNNER_TEMP/oxap-$target/bin" -type f ! -name 'oxap*')"
done
