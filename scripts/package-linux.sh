#!/bin/sh
# Builds the release and packs it as a tar.gz, with its SHA-256.
set -e
cd "$(dirname "$0")/.."
cargo build --release --locked -p desktop-ui
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
name="GPhotosUnlimitedDesktop-$version-linux-$(uname -m)"
rm -rf "dist/$name"
mkdir -p "dist/$name"
cp target/release/GPhotosUnlimitedDesktop packaging/GPhotosUnlimitedDesktop.desktop packaging/install.sh LICENSE THIRD_PARTY_NOTICES.md THIRD_PARTY_LICENSES.txt README.md "dist/$name"
cp crates/desktop-ui/assets/icon.svg "dist/$name/GPhotosUnlimitedDesktop.svg"
chmod +x "dist/$name/install.sh"
cd dist
tar -czf "$name.tar.gz" "$name"
sha256sum "$name.tar.gz" | tee "$name.tar.gz.sha256"
