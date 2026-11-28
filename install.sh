#!/usr/bin/env bash
# Installs ez-droid-share for the current user (no sudo):
#   - binary in ~/.local/bin
#   - icon and launcher in the applications menu
#   - autostart on login (can be disabled in Settings)
#
# Usage: ./install.sh              build and install
#        ./install.sh --uninstall  remove everything (except your settings)
set -euo pipefail

APP=ez-droid-share
BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

info() { printf '\033[1;32m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m==>\033[0m %s\n' "$*"; }

if [[ "${1:-}" == "--uninstall" ]]; then
    pkill -x "$APP" 2>/dev/null || true
    rm -f "$BIN_DIR/$APP" \
          "$DATA_DIR/applications/$APP.desktop" \
          "$DATA_DIR/icons/hicolor/scalable/apps/$APP.svg" \
          "$DATA_DIR/icons/hicolor/256x256/apps/$APP.png" \
          "$CONFIG_DIR/autostart/$APP.desktop"
    info "Uninstalled. Your settings are still in $CONFIG_DIR/$APP/ (delete them if you want)."
    exit 0
fi

command -v cargo >/dev/null || { warn "Rust is required: https://rustup.rs (or 'sudo pacman -S rust')"; exit 1; }

info "Building (release)…"
cargo build --release --manifest-path "$ROOT/Cargo.toml" -p "$APP"

info "Installing to $BIN_DIR"
install -Dm755 "$ROOT/target/release/$APP" "$BIN_DIR/$APP"
install -Dm644 "$ROOT/assets/$APP.svg" "$DATA_DIR/icons/hicolor/scalable/apps/$APP.svg"
install -Dm644 "$ROOT/assets/$APP.png" "$DATA_DIR/icons/hicolor/256x256/apps/$APP.png"
sed "s|^Exec=.*|Exec=$BIN_DIR/$APP|" "$ROOT/packaging/$APP.desktop" \
    | install -Dm644 /dev/stdin "$DATA_DIR/applications/$APP.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$DATA_DIR/applications" 2>/dev/null || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "$DATA_DIR/icons/hicolor" 2>/dev/null || true

# Autostart: the app keeps this file in sync with its "Open at login"
# setting; here we only create it the first time.
if [[ ! -f "$CONFIG_DIR/$APP/config.toml" || -f "$CONFIG_DIR/autostart/$APP.desktop" ]]; then
    mkdir -p "$CONFIG_DIR/autostart"
    cat > "$CONFIG_DIR/autostart/$APP.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=$APP
Comment=Receive files via Quick Share in the background
Exec="$BIN_DIR/$APP" --background
Icon=$APP
Terminal=false
X-GNOME-Autostart-enabled=true
X-KDE-autostart-after=panel
EOF
    info "Autostart enabled (you can turn it off in Settings)."
fi

# Firewall: the phone needs to connect to the receiving port.
PORT=$(grep -oP '^port\s*=\s*\K\d+' "$CONFIG_DIR/$APP/config.toml" 2>/dev/null || echo 9310)
if command -v ufw >/dev/null && systemctl is-active -q ufw 2>/dev/null; then
    warn "ufw is active. To RECEIVE files, open port $PORT:"
    echo "      sudo ufw allow $PORT/tcp && sudo ufw allow 5353/udp"
elif command -v firewall-cmd >/dev/null && systemctl is-active -q firewalld 2>/dev/null; then
    warn "firewalld is active. To RECEIVE files, open port $PORT:"
    echo "      sudo firewall-cmd --permanent --add-port=$PORT/tcp --add-service=mdns && sudo firewall-cmd --reload"
fi

case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) warn "$BIN_DIR is not in your PATH; add it to run '$APP' from a terminal." ;;
esac

info "Starting $APP in the system tray…"
pkill -x "$APP" 2>/dev/null || true
nohup "$BIN_DIR/$APP" --background >/dev/null 2>&1 &
info "Done! Find it in the applications menu as \"ez-droid-share\"."
