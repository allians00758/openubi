#!/bin/sh
# Installs OpenUbi for this user, without root: ~/.local/bin and the menu.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
mkdir -p "$HOME/.local/bin" "$data/applications" "$data/icons/hicolor/scalable/apps"
install -m755 "$here/openubi" "$HOME/.local/bin/openubi"
install -m644 "$here/openubi.svg" "$data/icons/hicolor/scalable/apps/openubi.svg"
sed "s|^Exec=.*|Exec=\"$HOME/.local/bin/openubi\"|" "$here/openubi.desktop" > "$data/applications/openubi.desktop"
echo "OpenUbi: $HOME/.local/bin/openubi"
