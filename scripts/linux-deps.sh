#!/bin/sh
# Installs what the build needs on Debian and Ubuntu, and any package named.
set -e
sudo apt-get update
sudo apt-get install -y build-essential cmake pkg-config libdbus-1-dev libfontconfig-dev libwayland-dev \
    libxkbcommon-dev libxkbcommon-x11-dev libx11-xcb-dev libxcb1-dev libvulkan1 "$@"
