#!/bin/sh
# Builds the release and packs it as an application in a ZIP, with its
# SHA-256. "arm64" or "x86_64" builds for that processor, whatever this Mac
# has; without it, for this one. The signature is local ("ad hoc"), not one of an Apple developer.
set -e
cd "$(dirname "$0")/.."
arch=${1:-$(uname -m)}
case "$arch" in
    arm64) target=aarch64-apple-darwin ;;
    x86_64) target=x86_64-apple-darwin ;;
    *) echo "unknown processor: $arch" >&2; exit 1 ;;
esac
cargo build --release --locked -p desktop-ui --target "$target"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
name="GPhotosUnlimitedDesktop-$version-macos-$arch"
app="dist/GPhotosUnlimitedDesktop.app"
icons="dist/icon.iconset"
rm -rf "$app" "$icons"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$icons"
cp "target/$target/release/GPhotosUnlimitedDesktop" "$app/Contents/MacOS/"
cp LICENSE THIRD_PARTY_NOTICES.md THIRD_PARTY_LICENSES.txt "$app/Contents/Resources/"
for size in 16 32 128 256; do
    sips -z $size $size crates/desktop-ui/assets/icon.png --out "$icons/icon_${size}x${size}.png" >/dev/null
done
for size in 16 128; do
    sips -z $((size * 2)) $((size * 2)) crates/desktop-ui/assets/icon.png --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/icon.icns"
rm -r "$icons"
cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key><string>GPhotosUnlimitedDesktop</string>
    <key>CFBundleIconFile</key><string>icon</string>
    <key>CFBundleIdentifier</key><string>io.github.googlephotosunlimiteddesktop.gphotosunlimiteddesktop</string>
    <key>CFBundleName</key><string>GPhotosUnlimitedDesktop</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
codesign --force --sign - "$app"
lipo "$app/Contents/MacOS/GPhotosUnlimitedDesktop" -verify_arch "$arch"
cd dist
rm -f "$name.zip"
ditto -c -k --keepParent "GPhotosUnlimitedDesktop.app" "$name.zip"
shasum -a 256 "$name.zip" | tee "$name.zip.sha256"
