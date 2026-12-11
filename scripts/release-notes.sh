#!/bin/sh
# Prints the release notes of one version: the `## [<version>]` section of
# CHANGELOG.md without its heading, up to the next `## ` heading (or the link
# definitions at the end of the file). Exits 1 when the section is missing or
# empty.
#
#   scripts/release-notes.sh <version> [<changelog>]   (default: CHANGELOG.md)
set -eu

if [ $# -lt 1 ] || [ $# -gt 2 ]; then
    echo "usage: $0 <version> [<changelog>]" >&2
    exit 2
fi
root=$(cd "$(dirname "$0")/.." && pwd)
changelog=${2:-"$root/CHANGELOG.md"}

notes=$(awk -v heading="## [$1]" '
    # The section heading, compared as text: a version is not a pattern.
    !found && (substr($0, 1, length(heading)) == heading) {
        rest = substr($0, length(heading) + 1)
        if (rest == "" || rest ~ /^ /) { found = 1; next }
    }
    found && (/^## / || /^\[[^]]*\]: /) { exit }
    found {
        # Blank lines are held back, so leading and trailing ones are dropped.
        if ($0 ~ /^[[:space:]]*$/) { if (printed) blank++; next }
        while (blank > 0) { print ""; blank-- }
        print
        printed = 1
    }
' "$changelog")
if [ -z "$notes" ]; then
    echo "error: $changelog has no release notes for $1 (a '## [$1]' section)" >&2
    exit 1
fi
printf '%s\n' "$notes"
