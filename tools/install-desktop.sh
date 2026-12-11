#!/usr/bin/env bash
# Adds Fader to the Ubuntu (GNOME) app grid and pins it to the dock.
# Run from anywhere after `cargo build --release -p fader-app`.
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
binary="$repo/target/release/fader"
apps="$HOME/.local/share/applications"
icons="$HOME/.local/share/icons/hicolor/scalable/apps"

if [[ ! -x "$binary" ]]; then
    echo "Build Fader first: cargo build --release -p fader-app" >&2
    exit 1
fi

mkdir -p "$apps" "$icons"
install -m 644 "$repo/assets/fader.svg" "$icons/fader.svg"

# The file name and StartupWMClass match the window's Wayland app id
# ("fader"), so the running window joins this dock icon.
cat > "$apps/fader.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Fader
GenericName=Digital Audio Workstation
Comment=Make beats with the FLkey Mini
Exec="$binary"
Path=$repo
Icon=fader
Terminal=false
Categories=AudioVideo;Audio;Music;
Keywords=DAW;music;beats;MIDI;synth;
StartupWMClass=fader
EOF

update-desktop-database "$apps" 2>/dev/null || true
gtk-update-icon-cache -q "$HOME/.local/share/icons/hicolor" 2>/dev/null || true

# Pin to the dock unless it is there already.
if command -v gsettings >/dev/null; then
    favourites="$(gsettings get org.gnome.shell favorite-apps)"
    if [[ "$favourites" != *"'fader.desktop'"* ]]; then
        gsettings set org.gnome.shell favorite-apps "${favourites%]}, 'fader.desktop']"
    fi
fi
echo "Fader is in the app grid and pinned to the dock."
