#!/usr/bin/env bash
# Instala ez-droid-share para el usuario actual (sin sudo):
#   - binario en ~/.local/bin
#   - ícono y lanzador en el menú de aplicaciones
#   - arranque automático al iniciar sesión (se puede desactivar en Ajustes)
#
# Uso: ./install.sh            compila e instala
#      ./install.sh --uninstall  lo quita todo (menos tus ajustes)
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
    info "Desinstalado. Tus ajustes siguen en $CONFIG_DIR/$APP/ (bórralos si quieres)."
    exit 0
fi

command -v cargo >/dev/null || { warn "Necesitas Rust: https://rustup.rs (o 'sudo pacman -S rust')"; exit 1; }

info "Compilando (release)…"
cargo build --release --manifest-path "$ROOT/Cargo.toml" -p "$APP"

info "Instalando en $BIN_DIR"
install -Dm755 "$ROOT/target/release/$APP" "$BIN_DIR/$APP"
install -Dm644 "$ROOT/assets/$APP.svg" "$DATA_DIR/icons/hicolor/scalable/apps/$APP.svg"
install -Dm644 "$ROOT/assets/$APP.png" "$DATA_DIR/icons/hicolor/256x256/apps/$APP.png"
sed "s|^Exec=.*|Exec=$BIN_DIR/$APP|" "$ROOT/packaging/$APP.desktop" \
    | install -Dm644 /dev/stdin "$DATA_DIR/applications/$APP.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$DATA_DIR/applications" 2>/dev/null || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "$DATA_DIR/icons/hicolor" 2>/dev/null || true

# Arranque automático: la app mantiene este archivo sincronizado con su ajuste
# "Abrir al iniciar sesión"; aquí solo lo creamos la primera vez.
if [[ ! -f "$CONFIG_DIR/$APP/config.toml" || -f "$CONFIG_DIR/autostart/$APP.desktop" ]]; then
    mkdir -p "$CONFIG_DIR/autostart"
    cat > "$CONFIG_DIR/autostart/$APP.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=$APP
Comment=Recibe archivos por Quick Share en segundo plano
Exec="$BIN_DIR/$APP" --background
Icon=$APP
Terminal=false
X-GNOME-Autostart-enabled=true
X-KDE-autostart-after=panel
EOF
    info "Arranque automático activado (puedes desactivarlo en Ajustes)."
fi

# Firewall: el teléfono necesita conectarse al puerto de recepción.
PORT=$(grep -oP '^port\s*=\s*\K\d+' "$CONFIG_DIR/$APP/config.toml" 2>/dev/null || echo 9310)
if command -v ufw >/dev/null && systemctl is-active -q ufw 2>/dev/null; then
    warn "ufw está activo. Para poder RECIBIR archivos abre el puerto $PORT:"
    echo "      sudo ufw allow $PORT/tcp && sudo ufw allow 5353/udp"
elif command -v firewall-cmd >/dev/null && systemctl is-active -q firewalld 2>/dev/null; then
    warn "firewalld está activo. Para poder RECIBIR archivos abre el puerto $PORT:"
    echo "      sudo firewall-cmd --permanent --add-port=$PORT/tcp --add-service=mdns && sudo firewall-cmd --reload"
fi

case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) warn "$BIN_DIR no está en tu PATH; agrégalo para poder escribir '$APP' en la terminal." ;;
esac

info "Iniciando $APP en la bandeja del sistema…"
pkill -x "$APP" 2>/dev/null || true
nohup "$BIN_DIR/$APP" --background >/dev/null 2>&1 &
info "¡Listo! Búscalo en el menú de aplicaciones como «ez-droid-share»."
