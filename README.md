# Eggman Sync

Lightweight, self-hosted cloud storage and real-time bidirectional folder synchronization built in a unified **Rust + React + Tauri 2.0** monorepo.

## Key Features

- **1 MiB BLAKE3 Delta Chunking:** Files are split into deterministic 1 MiB chunks hashed with BLAKE3. Only missing chunks are transferred across the network.
- **Data Integrity First:**
  - Atomic writes using temporary files (`.eggman.tmp.<uuid>`), `sync_all()`, and atomic rename — never overwriting destination files mid-transfer.
  - Zero-loss **409 conflict preservation**: simultaneous edits never clobber data; conflicting revisions are saved side-by-side as `<stem> (conflict YYYY-MM-DD HH-MM-SS <device>).<ext>` and surfaced in the Conflicts view.
  - 300ms file write-stability checks and 2s debounced filesystem watching (`notify-debouncer-full`) prevent uploading half-written creative project files.
- **Offline-Resilient SQLite WAL Sync Queue:** Pending uploads/deletes survive restarts and reconnect automatically with exponential backoff over WebSocket + HTTP.
- **Single Shared UI Across Browser & Desktop:** One React 19 + TypeScript + Tailwind CSS v4 codebase powers both the self-hosted web portal and the native cross-platform desktop app.
- **Native Desktop App on Linux, Windows & macOS:** Launches directly from your OS Application Launcher with single-instance focus, native folder picker, optional Launch at Login, and resilient system tray support.
- **Decoupled ArtCraft Bridge (Optional):** Cleanly coordinates pre-sync saves via CLI or JSON control channel without touching external application installation directories.

---

## Architecture & Monorepo Layout

```text
eggman-sync/
├── crates/
│   ├── eggman-common/   # Shared DTOs, path/symlink guards, BLAKE3 chunker, conflict naming
│   ├── eggman-server/   # Axum HTTP/WebSocket server, SQLite WAL state, content-addressed blob store
│   └── eggman-core/     # Local sync daemon, watcher, delta sync engine, offline queue, ArtCraft bridge
├── apps/
│   ├── web-ui/          # Shared Vite + React 19 + TypeScript + Tailwind CSS v4 UI
│   └── desktop/         # Tauri 2.0 desktop shell embedding eggman-core & bundled web-ui
├── packaging/
│   ├── arch/            # Arch Linux PKGBUILD
│   └── linux/           # FreeDesktop .desktop launcher & install/uninstall scripts
├── Dockerfile
└── docker-compose.yml
```

---

## Self-Hosting the Server

### Option 1: Docker Compose (Recommended)

```bash
docker compose up --build -d
```

> If your system uses standalone `docker-compose`, run `docker-compose up --build -d` instead.

The server starts on **`http://localhost:8080`** with persistent storage in the `eggman_data` Docker volume (`/data` inside the container). Open `http://localhost:8080` in your browser on first run to create your administrator account.

### Option 2: Native `eggman-server` Binary

Build the frontend and server binary:

```bash
npm --prefix apps/web-ui ci
npm --prefix apps/web-ui run build
cargo build --release -p eggman-server
./target/release/eggman-server
```

#### Server Environment Variables

| Variable | Default | Description |
| --- | --- | --- |
| `EGGMAN_BIND` | `0.0.0.0:8080` | HTTP/WebSocket listen address (`host:port`) |
| `EGGMAN_DATA_DIR` | `./eggman-data` | Directory for SQLite metadata DB and BLAKE3 chunk blobs |
| `EGGMAN_STATIC_DIR` | `./apps/web-ui/dist` | Path to built web UI static assets |
| `EGGMAN_JWT_SECRET` | Auto-generated in data dir | Secret key used to sign session JWTs |
| `EGGMAN_MAX_UPLOAD_MB` | `512` | Maximum single HTTP upload payload size in MiB |

---

## Installing & Launching the Desktop App (All OSs)

**Eggman Sync** compiles into a standalone native desktop application (`eggman-desktop`) with the web UI embedded and `eggman-core` running in-process — no terminal or Node dev server required.

### Linux

- **Prebuilt Releases (Debian / Ubuntu / Mint / Pop!_OS / Fedora / RHEL / Universal):**
  Download the `.deb`, `.rpm`, or `.AppImage` installer from [GitHub Releases](https://github.com/EggmanStudios5/EggmanSync/releases). Installing `.deb` or `.rpm` registers **Eggman Sync** automatically in your Application Launcher.
- **Arch Linux (`PKGBUILD`):**
  ```bash
  # Using packaging/arch/PKGBUILD with a source tarball or local tree
  cd packaging/arch && makepkg -si
  ```
- **Local Source Installer (All Linux Desktops — GNOME, KDE Plasma, XFCE, Cosmic, Rofi, Wofi):**
  ```bash
  ./packaging/linux/install-desktop.sh
  ```
  This builds the standalone release binary (if not already built), installs `eggman-desktop` to `~/.local/bin/`, installs multi-resolution icons to `~/.local/share/icons/hicolor/`, and registers `~/.local/share/applications/eggman-sync.desktop` so **Eggman Sync** appears immediately in your Application Launcher.
  To remove it later (preserving your local sync settings):
  ```bash
  ./packaging/linux/uninstall-desktop.sh
  ```

### Windows (10 / 11)

- Download and run `Eggman Sync_..._x64-setup.exe` (NSIS installer) or `.msi` from [GitHub Releases](https://github.com/EggmanStudios5/EggmanSync/releases), or build locally:
  ```powershell
  npm --prefix apps/web-ui ci
  npm --prefix apps/desktop ci
  npm --prefix apps/desktop run tauri -- build --bundles nsis,msi
  ```
- Once installed, launch **Eggman Sync** from the **Windows Start Menu** or Desktop shortcut. It supports Windows System Tray minimization and **Launch at Login**.

### macOS (11 Big Sur+)

- Download `Eggman Sync_...dmg` from [GitHub Releases](https://github.com/EggmanStudios5/EggmanSync/releases) (or build locally with `npm --prefix apps/desktop run tauri -- build --bundles dmg`), open the `.dmg`, and drag **Eggman Sync.app** into `/Applications`.
- Launch **Eggman Sync** from **Spotlight**, **Launchpad**, or `/Applications` with native Menu Bar tray integration and LaunchAgent autostart.

---

## Connecting Your Desktop App (Device Sync Token Workflow)

1. Open your self-hosted Eggman Sync web portal (for example `http://localhost:8080`) and sign in.
2. Go to **Settings → Device Sync Tokens**, enter a device label (such as `my-laptop`), generate a revocable **`egm_...`** token, and copy it.
3. Launch **Eggman Sync** from your OS Application Launcher.
4. On the sign-in screen, select the **Device Token** tab, enter your **Server URL** (e.g. `http://localhost:8080`), paste your **`egm_...`** token, and click **Connect with Token** (or sign in directly with Username & Password).
5. Open **Settings → Local Synced Folders → Add Folder**, select a remote workspace and a local folder, and real-time bidirectional delta sync starts automatically.

---

## Building & Testing from Source

### Prerequisites

- **Rust** (`cargo`, stable toolchain)
- **Node.js 22+** and **npm**
- **Linux desktop build dependencies** (Arch example): `webkit2gtk-4.1`, `gtk3`, `openssl`, `pkgconf` (and `libayatana-appindicator` optional at runtime for tray icons; if absent, Eggman Sync logs a warning and still runs normally in windowed mode). Debian/Ubuntu: `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `patchelf`, `libssl-dev`.

### Commands

```bash
# 1. Run frontend tests and build embedded UI assets
npm --prefix apps/web-ui ci
npm --prefix apps/web-ui test
npm --prefix apps/web-ui run build

# 2. Run all Rust tests (common, server integration, sync engine E2E, desktop)
cargo test --workspace

# 3. Run strict Clippy lints
cargo clippy --workspace --all-targets -- -D warnings

# 4. Build standalone release binaries
cargo build --release -p eggman-desktop -p eggman-server
```

---

## License

[GNU AGPLv3](LICENSE) — Copyright (c) 2026 Eggman Studios.
