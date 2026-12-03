#!/usr/bin/env bash
set -euo pipefail

PREFIX="${PREFIX:-${HOME}/.local}"
BIN_DIR="${PREFIX}/bin"
APPS_DIR="${PREFIX}/share/applications"
ICONS_DIR="${PREFIX}/share/icons/hicolor"

rm -f "${BIN_DIR}/eggman-desktop"
rm -f "${APPS_DIR}/eggman-sync.desktop"

for size in 32x32 64x64 128x128 256x256 512x512; do
  rm -f "${ICONS_DIR}/${size}/apps/eggman-sync.png"
done

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "${APPS_DIR}" >/dev/null 2>&1 || true
fi

if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "${ICONS_DIR}" >/dev/null 2>&1 || true
fi

echo "Removed Eggman Sync desktop binary, launcher entry, and icons from ${PREFIX}."
echo "(Local sync metadata under ~/.local/share/org.eggmansync.desktop was preserved.)"
