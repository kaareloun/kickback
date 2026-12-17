#!/bin/sh
# Installs Kickback for this user and adds it to the app launcher. Run it again to update.
set -eu
bin="${XDG_BIN_HOME:-$HOME/.local/bin}"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fL --progress-bar https://github.com/kaareloun/kickback/releases/latest/download/kickback-linux-x86_64.tar.gz | tar -xz -C "$tmp"
mkdir -p "$bin"
install -m 755 "$tmp/kickback/kickback" "$bin/kickback"
"$bin/kickback" --register
echo "Kickback is installed. Start it from your app launcher."
