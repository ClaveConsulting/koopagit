#!/bin/sh
# Regenerates the raster icons from koopagit-logo.svg. Needs Inkscape, and the
# JetBrains Mono font visible to fontconfig (the "GIT" text is live text);
# macOS's iconutil builds the .icns, and ico.py the Windows .ico.
#
#   assets/logo/render.sh
#   assets/logo/render.sh --ico-from-icns   only the .ico, from the committed
#                                           AppIcon.icns (no Inkscape needed;
#                                           macOS's iconutil and sips)
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
svg="$here/koopagit-logo.svg"

ico="$root/assets/windows/KoopaGit.ico"

# Windows program icon (Explorer, the taskbar, Add/Remove Programs): 16, 24,
# 32, 48 and 256 px, each a PNG inside the ICO.
if [ "${1:-}" = --ico-from-icns ]; then
    tmp=$(mktemp -d)
    set_dir=$tmp/AppIcon.iconset
    iconutil -c iconset -o "$set_dir" "$root/integrations/macos/Host/AppIcon.icns"
    sips -z 24 24 "$set_dir/icon_32x32.png" --out "$tmp/24.png" >/dev/null
    sips -z 48 48 "$set_dir/icon_32x32@2x.png" --out "$tmp/48.png" >/dev/null
    python3 "$here/ico.py" "$ico" "$set_dir/icon_16x16.png" "$tmp/24.png" \
        "$set_dir/icon_32x32.png" "$tmp/48.png" "$set_dir/icon_256x256.png"
    rm -rf "$tmp"
    exit 0
fi

png() {
    inkscape "$svg" --export-type=png --export-filename="$2" -w "$1" -h "$1" >/dev/null 2>&1
}

# Slint window icon (title bar / taskbar).
png 256 "$root/crates/koopagit-dialogs/ui/images/koopagit.png"

# macOS app bundle icon, also used for the Finder menu.
if command -v iconutil >/dev/null 2>&1; then
    set_dir=$(mktemp -d)/AppIcon.iconset
    mkdir -p "$set_dir"
    for s in 16 32 128 256 512; do
        png "$s" "$set_dir/icon_${s}x${s}.png"
        png $((s * 2)) "$set_dir/icon_${s}x${s}@2x.png"
    done
    iconutil -c icns -o "$root/integrations/macos/Host/AppIcon.icns" "$set_dir"
    rm -rf "$(dirname "$set_dir")"
fi

ico_dir=$(mktemp -d)
for s in 16 24 32 48 256; do png "$s" "$ico_dir/$s.png"; done
python3 "$here/ico.py" "$ico" "$ico_dir/16.png" "$ico_dir/24.png" "$ico_dir/32.png" \
    "$ico_dir/48.png" "$ico_dir/256.png"
rm -rf "$ico_dir"
