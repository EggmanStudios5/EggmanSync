# Eggman Sync — Web App & Server (`web-app/`)

This directory contains the **self-hosted Web App & Cloud Sync Server** for Eggman Sync:

- **[`frontend/`](frontend/):** React 19 + TypeScript + Vite + Tailwind CSS v4 browser portal (also bundled into the Desktop App so both share one UI codebase).
- **[`server/`](server/):** Rust (`axum` + `sqlx` SQLite WAL) HTTP/WebSocket API server (`eggman-server`) that serves the Web App UI, stores 1 MiB BLAKE3 deduplicated chunks, broadcasts real-time file/workspace events, and manages authentication & `egm_...` Device Sync Tokens.
- **[`installers/`](installers/):** Native build-and-run scripts for Linux, Windows, and macOS when running without Docker.

> Looking for the native sync client you launch from your OS Start Menu / Launchpad / App Launcher? See **[`../desktop-app/`](../desktop-app/)**.

---

## Running the Web App Across All Operating Systems

### 1. Docker Compose (Linux, Windows & macOS — Recommended)

From the repository root:

```bash
docker compose up --build -d
```

Open **`http://localhost:8080`** in your browser to complete first-run administrator setup.

### 2. Native Binary (No Docker)

From the repository root:

- **Linux:**
  ```bash
  ./web-app/installers/linux/run-server.sh
  ```
- **Windows (PowerShell):**
  ```powershell
  .\web-app\installers\windows\run-server.ps1
  ```
- **macOS:**
  ```bash
  ./web-app/installers/macos/run-server.sh
  ```

Pass `--rebuild` (`-Rebuild` on PowerShell) after pulling source updates to recompile both `frontend/` and `server/`.

---

## Configuration Environment Variables

| Variable | Default | Description |
| --- | --- | --- |
| `EGGMAN_BIND_ADDR` | `0.0.0.0:8080` | Bind address and port for HTTP, WebSocket, and Web UI |
| `EGGMAN_DATA_DIR` | `./eggman-data` | Path for SQLite database (`eggman.db`) and chunk store (`blobs/`) |
| `EGGMAN_STATIC_DIR` | `./web-app/frontend/dist` | Built frontend directory served by `eggman-server` |
| `EGGMAN_JWT_SECRET` | Auto-generated | Custom secret for signing JWT access tokens |
| `EGGMAN_ADMIN_USER` | *(unset)* | Optional first-boot admin username |
| `EGGMAN_ADMIN_PASS` | *(unset)* | Optional first-boot admin password |
