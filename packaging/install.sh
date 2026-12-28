#!/bin/sh
# Installs GPhotosUnlimitedDesktop for the current user, without administrator rights.
# "./install.sh --remove" takes it away and leaves the user's data.
set -e
cd "$(dirname "$0")"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
program="$HOME/.local/bin/GPhotosUnlimitedDesktop"
entry="$data/applications/GPhotosUnlimitedDesktop.desktop"
icon="$data/icons/hicolor/scalable/apps/GPhotosUnlimitedDesktop.svg"
if [ "$1" = --remove ]; then
    rm -f "$program" "$entry" "$icon"
    exit
fi
install -Dm755 GPhotosUnlimitedDesktop "$program"
install -Dm644 GPhotosUnlimitedDesktop.svg "$icon"
mkdir -p "$(dirname "$entry")"
sed "s|^Exec=.*|Exec=\"$program\"|" GPhotosUnlimitedDesktop.desktop >"$entry"
echo "Installed. GPhotosUnlimitedDesktop is in the menu of applications."
