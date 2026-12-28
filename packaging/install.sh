#!/bin/sh
# Installs Photon Harbor for the current user, without administrator rights.
# "./install.sh --remove" takes it away and leaves the user's data.
set -e
cd "$(dirname "$0")"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
program="$HOME/.local/bin/photon-harbor"
entry="$data/applications/photon-harbor.desktop"
icon="$data/icons/hicolor/scalable/apps/photon-harbor.svg"
if [ "$1" = --remove ]; then
    rm -f "$program" "$entry" "$icon"
    exit
fi
install -Dm755 photon-harbor "$program"
install -Dm644 photon-harbor.svg "$icon"
mkdir -p "$(dirname "$entry")"
sed "s|^Exec=.*|Exec=\"$program\"|" photon-harbor.desktop >"$entry"
echo "Installed. Photon Harbor is in the menu of applications."
