#!/usr/bin/env bash
set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "This installer must be run on macOS." >&2
  exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd)"

APP_BUNDLE="${REPO_ROOT}/target/release/bundle/macos/Eggman Sync.app"

if [[ ! -d "${APP_BUNDLE}" || "${1:-}" == "--rebuild" ]]; then
  echo "==> Installing frontend & Tauri CLI dependencies..."
  npm --prefix "${REPO_ROOT}/web-app/frontend" ci
  npm --prefix "${REPO_ROOT}/desktop-app" ci

  echo "==> Building macOS Eggman Sync.app bundle..."
  npm --prefix "${REPO_ROOT}/desktop-app" run tauri -- build --bundles app
fi

if [[ -w "/Applications" ]]; then
  DEST_DIR="/Applications"
else
  DEST_DIR="${HOME}/Applications"
  mkdir -p "${DEST_DIR}"
fi

echo "==> Installing 'Eggman Sync.app' to ${DEST_DIR}..."
rm -rf "${DEST_DIR}/Eggman Sync.app"
cp -R "${APP_BUNDLE}" "${DEST_DIR}/Eggman Sync.app"

echo ""
echo "Eggman Sync Desktop App is installed at '${DEST_DIR}/Eggman Sync.app'!"
echo "Launch 'Eggman Sync' from Spotlight, Launchpad, or Finder."
