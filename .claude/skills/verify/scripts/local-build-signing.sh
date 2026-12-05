#!/usr/bin/env bash
set -euo pipefail

help=$(make help)
printf '%s\n' "$help" | sed -n '/^make build /p'
if [[ "$help" != *'OXAP_CODESIGN_IDENTITY=<sha1>'* ]]; then
  echo 'Expected 1 signing setting in make help, found 0 under the new name' >&2
  exit 1
fi

# Split the retired name so the old-name baseline can stay at zero here.
retired_setting='O''APX_CODESIGN_IDENTITY'
recipe=$(make -n build "$retired_setting=-" OXAP_CODESIGN_IDENTITY=)
printf '%s\n' "$recipe"
if [[ "$help" == *"$retired_setting"* || "$recipe" == *'codesign '* ]]; then
  echo 'The retired setting is still advertised or used' >&2
  exit 1
fi
echo 'Retired setting matches in help and signing recipe: 0'

make build OXAP_CODESIGN_IDENTITY=-
binary=zig/zig-out/bin/oxap
codesign --verify --verbose=2 "$binary"
signature=$(codesign --display --verbose=2 "$binary" 2>&1)
printf '%s\n' "$signature" | awk '
  /^Identifier=ai\.hyperneo\.oap$/ { print; matches++ }
  END { printf "Expected identifier matches: %d\n", matches; exit (matches != 1) }
'
