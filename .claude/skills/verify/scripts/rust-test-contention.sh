#!/bin/sh
# Usage: rust-test-contention.sh <package> <test-target> <test-name> [workers] [rounds]
# Runs the whole test binary in <workers> parallel loops so its own tests
# contend for the CPU, then counts how often <test-name> alone failed.
set -u
package=$1 target=$2 name=$3 workers=${4:-24} rounds=${5:-10}
cd "$(dirname "$0")/../../../../rust" || exit 2
binary=$(cargo test -p "$package" --test "$target" --no-run --message-format=json 2>/dev/null |
  python3 -c 'import json,sys
for line in sys.stdin:
    m = json.loads(line)
    if m.get("reason") == "compiler-artifact" and m.get("executable") and m["target"]["name"] == sys.argv[1]:
        print(m["executable"])' "$target" | tail -1)
[ -x "$binary" ] || { echo "no test binary for $package/$target" >&2; exit 2; }
logs=$(mktemp -d "${TMPDIR:-/tmp}/rust-contention.XXXXXX")
w=1
while [ "$w" -le "$workers" ]; do
  (r=1; while [ "$r" -le "$rounds" ]; do "$binary" >"$logs/$w-$r.log" 2>&1; r=$((r + 1)); done) &
  w=$((w + 1))
done
wait
runs=$(ls "$logs" | wc -l | tr -d ' ')
passed=$(cat "$logs"/*.log | grep -c "^test $name ... ok$")
failed=$(cat "$logs"/*.log | grep -c "^test $name ... FAILED$")
echo "logs=$logs runs=$runs $name passed=$passed failed=$failed"
cat "$logs"/*.log | awk -v head="---- $name stdout ----" '
  $0 == head { inside = 1; next }
  /^---- / { inside = 0 }
  inside && /panicked at/ { want = 1; next }
  want { print; want = 0 }' | sort | uniq -c
[ "$failed" -eq 0 ] && [ "$passed" -eq "$runs" ]
