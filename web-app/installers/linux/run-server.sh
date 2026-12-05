#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd)"

REBUILD=0
if [[ "${1:-}" == "--rebuild" ]]; then
  REBUILD=1
fi

FRONTEND_INDEX="${REPO_ROOT}/web-app/frontend/dist/index.html"
SERVER_BIN="${REPO_ROOT}/target/release/eggman-server"

if [[ ! -f "${FRONTEND_INDEX}" || "${REBUILD}" -eq 1 ]]; then
  echo "==> Building Eggman Sync Web App frontend..."
  if [[ ! -d "${REPO_ROOT}/web-app/frontend/node_modules" ]]; then
    npm --prefix "${REPO_ROOT}/web-app/frontend" install
  fi
  npm --prefix "${REPO_ROOT}/web-app/frontend" run build
fi

if [[ ! -x "${SERVER_BIN}" || "${REBUILD}" -eq 1 ]]; then
  echo "==> Building eggman-server release binary..."
  cargo build --release --manifest-path "${REPO_ROOT}/Cargo.toml" -p eggman-server
fi

export EGGMAN_BIND_ADDR="${EGGMAN_BIND_ADDR:-0.0.0.0:8080}"
export EGGMAN_DATA_DIR="${EGGMAN_DATA_DIR:-${REPO_ROOT}/eggman-data}"
export EGGMAN_STATIC_DIR="${EGGMAN_STATIC_DIR:-${REPO_ROOT}/web-app/frontend/dist}"

echo "==> Starting Eggman Sync Web App & Server at http://${EGGMAN_BIND_ADDR}"
echo "    Data directory:   ${EGGMAN_DATA_DIR}"
echo "    Static Web UI:    ${EGGMAN_STATIC_DIR}"
exec "${SERVER_BIN}"
