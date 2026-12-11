#!/bin/sh
# Assembles KoopaGit.app with the Finder Sync extension and the Rust binaries,
# ad-hoc signed for local use.
#
#   integrations/macos/build.sh [output-dir]      (default: target/macos)
#   KOOPAGIT_TARGET=<rust target triple>          optional: aarch64-apple-darwin or
#                                                 x86_64-apple-darwin (default: this Mac's)
#
# Then: open <output-dir>/KoopaGit.app   and enable the extension
#       (pluginkit -e use -i dev.koopagit.FinderSync).
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out=${1:-"$root/target/macos"}
app="$out/KoopaGit.app"
appex="$app/Contents/PlugIns/KoopaGitFinderSync.appex"
sdk=$(xcrun --sdk macosx --show-sdk-path)
# macOS accepts only digits and dots in the bundle versions: 0.2.0 for 0.2.0-rc.1.
version=$("$root/scripts/workspace-version.sh")
numeric_version=${version%%-*}

triple=${KOOPAGIT_TARGET:-}
if [ -n "$triple" ]; then
    case $triple in
        aarch64-apple-darwin) arch=arm64 ;;
        x86_64-apple-darwin) arch=x86_64 ;;
        *)
            echo "error: KOOPAGIT_TARGET must be aarch64-apple-darwin or x86_64-apple-darwin, not $triple" >&2
            exit 2
            ;;
    esac
    set -- --target "$triple"
    release="$root/target/$triple/release"
else
    arch=$(uname -m)
    set --
    release="$root/target/release"
fi
target="$arch-apple-macos12.0"

cargo build --release --locked --manifest-path "$root/Cargo.toml" "$@" \
    -p koopagit-shell -p koopagit-proc -p koopagit-merge -p koopagit-askpass

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$appex/Contents/MacOS"

# Host app.
cp "$here/Host/Info.plist" "$app/Contents/Info.plist"
cp "$here/Host/AppIcon.icns" "$app/Contents/Resources/"
xcrun swiftc -O -sdk "$sdk" -target "$target" \
    -o "$app/Contents/MacOS/KoopaGit" "$here/Host/main.swift"
for bin in koopagit-shell koopagit-proc koopagit-merge koopagit-askpass; do
    cp "$release/$bin" "$app/Contents/MacOS/"
done

# Finder Sync extension (an app extension's entry point is NSExtensionMain).
# -parse-as-library: otherwise the single file is compiled as a script whose
# globals are initialised by a `main` that never runs.
cp "$here/FinderSync/Info.plist" "$appex/Contents/Info.plist"
xcrun swiftc -O -sdk "$sdk" -target "$target" -parse-as-library \
    -application-extension -module-name KoopaGitFinderSync \
    -framework FinderSync \
    -Xlinker -e -Xlinker _NSExtensionMain \
    -o "$appex/Contents/MacOS/KoopaGitFinderSync" "$here/FinderSync/FinderSync.swift"

for plist in "$app/Contents/Info.plist" "$appex/Contents/Info.plist"; do
    plutil -replace CFBundleShortVersionString -string "$numeric_version" "$plist"
    plutil -replace CFBundleVersion -string "$numeric_version" "$plist"
done

# Sign inside-out: helpers, extension (sandboxed), then the app.
codesign --force --sign - "$app/Contents/MacOS/koopagit-shell" "$app/Contents/MacOS/koopagit-proc" \
    "$app/Contents/MacOS/koopagit-merge" "$app/Contents/MacOS/koopagit-askpass"
codesign --force --sign - --entitlements "$here/FinderSync/FinderSync.entitlements" "$appex"
codesign --force --sign - "$app"

echo "Built $app"
