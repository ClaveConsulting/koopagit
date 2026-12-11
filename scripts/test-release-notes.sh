#!/bin/sh
# Checks scripts/release-notes.sh against scripts/testdata/CHANGELOG.md: a
# present section, the last section, a missing one and an empty one.
#
#   scripts/test-release-notes.sh
set -eu

here=$(cd "$(dirname "$0")" && pwd)
notes=$here/release-notes.sh
fixture=$here/testdata/CHANGELOG.md
failed=0

expect() {
    name=$1 want=$2
    shift 2
    if got=$("$@" 2>/dev/null); then status=0; else status=$?; fi
    if [ "$got" = "$want" ] && { [ -n "$want" ] || [ "$status" = 1 ]; }; then
        echo "ok: $name"
    else
        echo "FAIL: $name (exit status $status)"
        printf -- '--- want\n%s\n--- got\n%s\n' "$want" "$got"
        failed=1
    fi
}

expect "a present section" "### Added

- The second feature.

### Fixed

- A fix in 0.2.0." "$notes" 0.2.0 "$fixture"
expect "the last section stops at the links" "### Added

- The first feature." "$notes" 0.1.0 "$fixture"
expect "a missing section exits 1" "" "$notes" 9.9.9 "$fixture"
expect "an empty section exits 1" "" "$notes" 0.1.1 "$fixture"
expect "a version is not a pattern" "" "$notes" 0.1.. "$fixture"

exit "$failed"
