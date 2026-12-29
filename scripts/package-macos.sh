#!/bin/sh
# Builds the release and packs it as an application in a ZIP, with its
# SHA-256. The signature is local ("ad hoc"), not one of an Apple developer.
set -e
cd "$(dirname "$0")/.."
cargo build --release --locked -p desktop-ui
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
name="GPhotosUnlimitedDesktop-$version-macos-$(uname -m)"
app="dist/GPhotosUnlimitedDesktop.app"
icons="dist/icon.iconset"
rm -rf "$app" "$icons"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$icons"
cp target/release/GPhotosUnlimitedDesktop "$app/Contents/MacOS/"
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
cd dist
rm -f "$name.zip"
ditto -c -k --keepParent "GPhotosUnlimitedDesktop.app" "$name.zip"
shasum -a 256 "$name.zip" | tee "$name.zip.sha256"
