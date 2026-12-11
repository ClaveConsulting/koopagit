#!/bin/sh
# Prints KoopaGit's version: `[workspace.package] version` in Cargo.toml.
#
#   scripts/workspace-version.sh
#
# The one place that reads it; integrations/macos/build.sh and
# scripts/package-release.sh call this.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n '/^\[workspace\.package\]/,/^\[/{
s/^version *= *"\([^"]*\)".*/\1/p
}' "$root/Cargo.toml" | head -n 1)
if [ -z "$version" ]; then
    echo "error: no version in [workspace.package] of $root/Cargo.toml" >&2
    exit 1
fi
echo "$version"
