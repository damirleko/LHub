#!/bin/bash
# Builds LHub and installs it for the current user as a copy, so `cargo clean` or another branch in
# this folder does not change the installed program. Restarts the background service if it is on.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --locked
target="$(cargo metadata --no-deps --locked --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
config="${XDG_CONFIG_HOME:-$HOME/.config}"

mkdir -p ~/.local/bin
# Through a rename: the old program may be running.
install -m 755 "$target/debug/lhub" ~/.local/bin/.lhub.new
mv -fT ~/.local/bin/.lhub.new ~/.local/bin/lhub
install -Dm 644 -t "$data/applications" data/*.desktop
install -Dm 644 -t "$data/icons/hicolor/scalable/apps" data/*.svg
install -Dm 644 -t "$config/systemd/user" data/lhub.service
systemctl --user daemon-reload
systemctl --user try-restart lhub.service

if command -v omarchy >/dev/null; then
  mkdir -p "$config/omarchy/plugins/damir.lhub"
  cp -r traka/damir.lhub/. "$config/omarchy/plugins/damir.lhub/"
fi
echo "LHub je instaliran."
