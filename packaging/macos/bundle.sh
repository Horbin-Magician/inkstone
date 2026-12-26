#!/bin/bash
set -euo pipefail

if [[ "$(uname -s)" != Darwin ]]; then
    echo "This script requires macOS." >&2
    exit 1
fi
profile=debug
build_args=()
case "${1:-}" in
    '') ;;
    --release) profile=release; build_args+=(--release) ;;
    *) echo "Usage: $0 [--release]" >&2; exit 1 ;;
esac
if [[ $# -gt 1 ]]; then
    echo "Usage: $0 [--release]" >&2
    exit 1
fi
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"
cargo build --locked -p inkstone-desktop -p inkstone-mcp --bin inkstone --bin inkstone-mcp \
    --target-dir "$root/target" ${build_args[@]+"${build_args[@]}"}
bundle="${INKSTONE_BUNDLE_PATH:-$root/target/$profile/墨砚.app}"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
iconset="$root/target/$profile/Inkstone.iconset"
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" crates/inkstone-desktop/assets/inkstone-icon.png \
        --out "$iconset/icon_${size}x${size}.png" >/dev/null
    double_size=$((size * 2))
    sips -z "$double_size" "$double_size" crates/inkstone-desktop/assets/inkstone-icon.png \
        --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$bundle/Contents/Resources/Inkstone.icns"
cp packaging/macos/Info.plist "$bundle/Contents/Info.plist"
version="$(cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "inkstone-desktop"))')"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $version" "$bundle/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $version" "$bundle/Contents/Info.plist"
cp "target/$profile/inkstone" "target/$profile/inkstone-mcp" "$bundle/Contents/MacOS/"
python3 packaging/pdfium.py mac-arm64 "$bundle/Contents/MacOS"
mv "$bundle/Contents/MacOS/pdfium-licenses"/* "$bundle/Contents/Resources/"
rmdir "$bundle/Contents/MacOS/pdfium-licenses"
codesign --force --sign - "$bundle/Contents/MacOS/libpdfium.dylib"
if [[ "$profile" == release ]]; then
    strip "$bundle/Contents/MacOS/inkstone" "$bundle/Contents/MacOS/inkstone-mcp"
fi
codesign --force --sign - "$bundle/Contents/MacOS/inkstone-mcp"
codesign --force --sign - "$bundle"
codesign --verify --deep --strict "$bundle"
printf 'Built %s\n' "$bundle"
