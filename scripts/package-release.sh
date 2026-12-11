#!/bin/sh
# Builds KoopaGit for one platform and packages it as a release archive:
# <output>/koopagit-<version>-<platform>.tar.gz (.zip on Windows), with one top
# folder of the same name. The extracted folder is an installer folder: its
# install.sh / install.ps1 installs the programs next to it.
#
#   scripts/package-release.sh <platform> [<output folder>]   (default: target/dist)
#
# <platform> is windows-x64, macos-arm64, macos-x86_64 or linux-x86_64. Each is
# built on its own system (macos-x86_64 on any Mac); on Windows the script runs
# under Git Bash. The release workflow sets KOOPAGIT_PREBUILT=1 for the build.
set -eu

usage() {
    echo "usage: $0 windows-x64|macos-arm64|macos-x86_64|linux-x86_64 [<output folder>]" >&2
    exit 2
}

[ $# -ge 1 ] && [ $# -le 2 ] || usage
platform=$1
root=$(cd "$(dirname "$0")/.." && pwd)
version=$("$root/scripts/workspace-version.sh")
numeric_version=${version%%-*}
name=koopagit-$version-$platform

case $platform in
    windows-x64) triple=x86_64-pc-windows-msvc ext=zip ;;
    macos-arm64) triple=aarch64-apple-darwin ext=tar.gz ;;
    macos-x86_64) triple=x86_64-apple-darwin ext=tar.gz ;;
    linux-x86_64) triple=x86_64-unknown-linux-gnu ext=tar.gz ;;
    *) usage ;;
esac

out=${2:-"$root/target/dist"}
mkdir -p "$out"
out=$(cd "$out" && pwd)
dir=$out/$name
archive=$out/$name.$ext
rm -rf "$dir" "$archive"
mkdir -p "$dir"

# The overlay icons of the Explorer extension. Mirrors $OverlayIcons in install.ps1.
OVERLAY_ICONS="Conflict Modified Deleted ReadOnly Locked Added Normal Ignored Unversioned"

# ---------------------------------------------------------------- build

release=$root/target/$triple/release
build() {
    echo "Building KoopaGit $version for $platform ($triple)"
    cargo build --release --locked --manifest-path "$root/Cargo.toml" --target "$triple" \
        -p koopagit-shell -p koopagit-proc -p koopagit-merge -p koopagit-askpass "$@"
}

case $platform in
    windows-x64)
        build -p koopagit-explorer
        for f in koopagit-proc.exe koopagit-merge.exe koopagit-askpass.exe koopagit_explorer.dll; do
            cp "$release/$f" "$dir/"
        done
        mkdir -p "$dir/icons"
        for n in $OVERLAY_ICONS; do
            cp "$root/crates/koopagit-explorer/icons/${n}Icon.ico" "$dir/icons/"
        done
        cp "$root/install.ps1" "$dir/"
        ;;
    macos-*)
        echo "Building KoopaGit.app $version for $platform ($triple)"
        KOOPAGIT_TARGET=$triple "$root/integrations/macos/build.sh" "$dir"
        mkdir -p "$dir/integrations/macos"
        cp "$root/integrations/macos/install.sh" "$dir/integrations/macos/"
        cp "$root/install.sh" "$dir/"
        ;;
    linux-x86_64)
        build
        mkdir -p "$dir/bin" "$dir/integrations/nautilus/emblems"
        for f in koopagit-shell koopagit-proc koopagit-merge koopagit-askpass; do
            cp "$release/$f" "$dir/bin/"
        done
        cp "$root/integrations/nautilus/install.sh" "$root/integrations/nautilus/koopagit_nautilus.py" \
            "$dir/integrations/nautilus/"
        cp "$root"/integrations/nautilus/emblems/*.svg "$dir/integrations/nautilus/emblems/"
        cp "$root/install.sh" "$dir/"
        ;;
esac
echo "$version" >"$dir/VERSION"
cp "$root/LICENSE" "$root/README.md" "$dir/"

# ---------------------------------------------------------------- checks

failed=0
fail() {
    echo "error: $*" >&2
    failed=1
}

# Every file the archive must hold.
files="VERSION LICENSE README.md"
case $platform in
    windows-x64)
        files="$files install.ps1 koopagit-proc.exe koopagit-merge.exe koopagit-askpass.exe koopagit_explorer.dll"
        for n in $OVERLAY_ICONS; do files="$files icons/${n}Icon.ico"; done
        ;;
    macos-*)
        files="$files install.sh integrations/macos/install.sh KoopaGit.app/Contents/Info.plist"
        for f in KoopaGit koopagit-shell koopagit-proc koopagit-merge koopagit-askpass; do
            files="$files KoopaGit.app/Contents/MacOS/$f"
        done
        files="$files KoopaGit.app/Contents/PlugIns/KoopaGitFinderSync.appex/Contents/MacOS/KoopaGitFinderSync"
        ;;
    linux-x86_64)
        files="$files install.sh bin/koopagit-shell bin/koopagit-proc bin/koopagit-merge bin/koopagit-askpass"
        files="$files integrations/nautilus/install.sh integrations/nautilus/koopagit_nautilus.py"
        for f in "$root"/integrations/nautilus/emblems/*.svg; do
            files="$files integrations/nautilus/emblems/$(basename "$f")"
        done
        ;;
esac
for f in $files; do
    [ -e "$dir/$f" ] || fail "$name/$f is missing"
done

case $platform in
    linux-x86_64)
        # The shared libraries the programs may need. A new one goes into the
        # installer's runtime packages (linux_runtime_packages in install.sh) too.
        allowed=" libc.so.6 libm.so.6 libgcc_s.so.1 libpthread.so.0 libdl.so.2 librt.so.1 ld-linux-x86-64.so.2 libfontconfig.so.1 "
        for f in koopagit-shell koopagit-proc koopagit-merge koopagit-askpass; do
            for lib in $(readelf -d "$dir/bin/$f" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p'); do
                case $allowed in
                    *" $lib "*) ;;
                    *) fail "bin/$f needs $lib, which the installer does not install (add it to linux_runtime_packages in install.sh and to the list above)" ;;
                esac
            done
        done
        ;;
    windows-x64)
        exe=$(cygpath -w "$dir/koopagit-proc.exe")
        info=$(powershell -NoProfile -Command "\$v = (Get-Item -LiteralPath '$exe').VersionInfo; \$v.ProductName; \$v.ProductVersion" | tr -d '\r')
        product=$(printf '%s\n' "$info" | sed -n 1p)
        product_version=$(printf '%s\n' "$info" | sed -n 2p)
        [ "$product" = KoopaGit ] || fail "koopagit-proc.exe's ProductName is '$product', not 'KoopaGit'"
        [ "$product_version" = "$version" ] || fail "koopagit-proc.exe's ProductVersion is '$product_version', not '$version'"
        ;;
    macos-*)
        codesign --verify --deep --strict "$dir/KoopaGit.app" || fail "the signature of KoopaGit.app does not verify"
        bundle_version=$(plutil -extract CFBundleShortVersionString raw "$dir/KoopaGit.app/Contents/Info.plist")
        [ "$bundle_version" = "$numeric_version" ] ||
            fail "KoopaGit.app's CFBundleShortVersionString is '$bundle_version', not '$numeric_version'"
        ;;
esac
if [ "$failed" = 1 ]; then
    echo "error: $name did not pass its checks; no archive written" >&2
    exit 1
fi

# ---------------------------------------------------------------- archive

if [ "$platform" = windows-x64 ]; then
    powershell -NoProfile -Command "Compress-Archive -Path '$(cygpath -w "$dir")' -DestinationPath '$(cygpath -w "$archive")'"
else
    # COPYFILE_DISABLE: macOS's tar would otherwise add ._ files.
    COPYFILE_DISABLE=1 tar -czf "$archive" -C "$out" "$name"
fi
echo "Packaged $archive"
