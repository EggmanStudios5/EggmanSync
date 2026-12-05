#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd)"

PREFIX="${PREFIX:-${HOME}/.local}"
BIN_DIR="${PREFIX}/bin"
APPS_DIR="${PREFIX}/share/applications"
ICONS_DIR="${PREFIX}/share/icons/hicolor"

REBUILD=0
if [[ "${1:-}" == "--rebuild" ]]; then
  REBUILD=1
fi

RELEASE_BIN="${REPO_ROOT}/target/release/eggman-desktop"

if [[ ! -x "${RELEASE_BIN}" || "${REBUILD}" -eq 1 ]]; then
  echo "==> Building Eggman Sync shared web UI..."
  if [[ ! -d "${REPO_ROOT}/web-app/frontend/node_modules" ]]; then
    npm --prefix "${REPO_ROOT}/web-app/frontend" install
  fi
  npm --prefix "${REPO_ROOT}/web-app/frontend" run build

  echo "==> Building standalone eggman-desktop release binary..."
  cargo build --release --manifest-path "${REPO_ROOT}/Cargo.toml" -p eggman-desktop
fi

echo "==> Installing binary to ${BIN_DIR}/eggman-desktop"
install -Dm755 "${RELEASE_BIN}" "${BIN_DIR}/eggman-desktop"

echo "==> Installing application icons to ${ICONS_DIR}"
ICON_SRC="${REPO_ROOT}/desktop-app/src-tauri/icons"
install -Dm644 "${ICON_SRC}/32x32.png"      "${ICONS_DIR}/32x32/apps/eggman-sync.png"
install -Dm644 "${ICON_SRC}/64x64.png"      "${ICONS_DIR}/64x64/apps/eggman-sync.png"
install -Dm644 "${ICON_SRC}/128x128.png"    "${ICONS_DIR}/128x128/apps/eggman-sync.png"
install -Dm644 "${ICON_SRC}/128x128@2x.png" "${ICONS_DIR}/256x256/apps/eggman-sync.png"
install -Dm644 "${ICON_SRC}/512x512.png"    "${ICONS_DIR}/512x512/apps/eggman-sync.png"

echo "==> Registering desktop launcher entry at ${APPS_DIR}/eggman-sync.desktop"
install -dm755 "${APPS_DIR}"
sed "s|^Exec=eggman-desktop$|Exec=${BIN_DIR}/eggman-desktop|" \
  "${SCRIPT_DIR}/eggman-sync.desktop" > "${APPS_DIR}/eggman-sync.desktop"
chmod 644 "${APPS_DIR}/eggman-sync.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "${APPS_DIR}" >/dev/null 2>&1 || true
fi

if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "${ICONS_DIR}" >/dev/null 2>&1 || true
fi

echo ""
echo "Eggman Sync Desktop App is installed!"
echo "Launch 'Eggman Sync' from your Desktop Application Launcher"
echo "(GNOME Activities, KDE Plasma, XFCE, Cosmic, Rofi, Wofi, etc.),"
echo "or run: ${BIN_DIR}/eggman-desktop"
