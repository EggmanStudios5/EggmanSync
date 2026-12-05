# Self-hosted cloud storage and real-time folder sync across Linux, Windows, and macOS — a lightweight open-source alternative to Google Drive and Dropbox

**Eggman Sync** lets you run your own private cloud drive on a single server or Docker container and keep folders synchronized in real time across all your computers — without monthly subscriptions, heavy Nextcloud-style stacks, or handing your files to third parties. Built in **Rust + React 19 + Tauri 2.0**.

Eggman Sync is split into **two clear applications** inside one repository:

| Component | Folder | Binary / Runtime | What It Does |
| --- | --- | --- | --- |
| **Web App** *(Server + Browser Portal)* | [`web-app/`](web-app/) | `eggman-server` + static Web UI (`http://localhost:8080`) | Self-hosted cloud server and Google Drive-style browser portal. Stores 1 MiB BLAKE3 content-addressed chunks, manages workspaces/trash/conflicts, and issues `egm_...` Device Sync Tokens. |
| **Desktop App** *(Native Sync Client)* | [`desktop-app/`](desktop-app/) | `eggman-desktop` (Linux, Windows, macOS) | Standalone native desktop app launched from your OS Application Launcher (Start Menu, Launchpad/Spotlight, GNOME/KDE/Rofi). Connects to your Web App server URL and syncs local folders in real time. |

---

## Repository File Structure

```text
eggman-sync/
├── web-app/                          # SELF-HOSTED WEB APP & CLOUD SERVER
│   ├── README.md                     # Web App & Server setup guide
│   ├── frontend/                     # React 19 + TypeScript + Vite + Tailwind CSS v4 UI
│   ├── server/                       # Axum HTTP/WebSocket API & static file server (eggman-server)
│   └── installers/                   # Native no-Docker build & run scripts
│       ├── linux/run-server.sh
│       ├── windows/run-server.ps1
│       └── macos/run-server.sh
│
├── desktop-app/                      # NATIVE CROSS-PLATFORM DESKTOP APP
│   ├── README.md                     # Desktop App installation & usage guide
│   ├── package.json                  # Tauri 2.0 CLI scripts
│   ├── src-tauri/                    # Native desktop shell, icons & OS bundle config (eggman-desktop)
│   └── installers/                   # Native OS Application Launcher installers
│       ├── linux/
│       │   ├── install.sh            # Installs binary + icons + .desktop launcher
│       │   ├── uninstall.sh          # Removes desktop launcher & binary
│       │   ├── eggman-sync.desktop   # FreeDesktop launcher entry
│       │   └── arch/PKGBUILD         # Arch Linux makepkg recipe
│       ├── windows/install.ps1       # Builds & runs Windows NSIS Start Menu installer
│       └── macos/install.sh          # Builds & installs Eggman Sync.app into /Applications
│
├── crates/                           # SHARED RUST CORE LIBRARIES
│   ├── eggman-common/                # Shared DTOs, 1 MiB BLAKE3 chunking, path & conflict safety
│   └── eggman-core/                  # Local sync daemon, 2s debounced watcher, SQLite offline queue
│
├── Dockerfile                        # Multi-stage container build for the Web App & Server
├── docker-compose.yml                # One-command self-hosted Web App stack
├── Cargo.toml                        # Unified Rust workspace manifest
└── LICENSE                           # GNU AGPLv3
```

---

## Core Capabilities

- **1 MiB BLAKE3 Content-Addressed Delta Sync:** Splits files into deterministic 1 MiB chunks hashed with BLAKE3 and transfers only missing chunks.
- **Zero-Loss Data Integrity:**
  - Atomic writes via temporary files (`.eggman.tmp.<uuid>`) + `sync_all()` + atomic rename.
  - Automatic **409 conflict preservation** saves concurrent edits side-by-side instead of overwriting work, and surfaces them in the **Conflicts** view.
  - 300ms file write-stability checks and 2-second debounced filesystem watching prevent syncing half-saved files.
- **Offline Queue & Auto-Reconnect:** Local SQLite WAL queue persists pending changes offline and reconciles automatically when the server returns.
- **Direct Login Flow:** The Desktop App opens straight to the login menu with zero automatic startup connections — enter your server address (`http://127.0.0.1:8080` or `https://sync.yourdomain.com`), sign in with **Username & Password** or a revocable **`egm_...` Device Token**, and start syncing.

---

## 1. Installing & Running the Web App (Server + Browser Portal)

You only need **one** Web App server instance (on a home server, VPS, NAS, or your own computer). Once running, open **`http://localhost:8080`** (or your server IP/domain) in any browser.

### Option A: Docker (Recommended — Linux, Windows & macOS)

Works identically on **Linux** (Docker Engine), **Windows 10/11** (Docker Desktop), and **macOS** (Docker Desktop or OrbStack):

```bash
docker compose up --build -d
```

> Using standalone `docker-compose`? Run `docker-compose up --build -d` instead.

- **Web Portal URL:** `http://localhost:8080`
- **Persistent Data:** Stored in the `eggman_data` Docker volume (`/data` inside the container).
- **Stop Server:** `docker compose down`

### Option B: Native Web App Server (No Docker — All OSs)

Requires **Rust** (stable) and **Node.js 22+**.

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

*(You can also download the prebuilt `eggman-server-linux-x86_64.tar.gz` bundle from [GitHub Releases](https://github.com/EggmanStudios5/EggmanSync/releases).)*

#### Web App Server Environment Variables

| Variable | Default | Description |
| --- | --- | --- |
| `EGGMAN_BIND_ADDR` | `0.0.0.0:8080` | HTTP & WebSocket listen address (`host:port`) |
| `EGGMAN_DATA_DIR` | `./eggman-data` | Storage directory for `eggman.db` (SQLite WAL) and `blobs/` |
| `EGGMAN_STATIC_DIR` | `./web-app/frontend/dist` | Directory containing built Web App frontend assets |
| `EGGMAN_JWT_SECRET` | Auto-generated in data dir | Secret used to sign session tokens |
| `EGGMAN_ADMIN_USER` | *(unset)* | Optional initial admin username seeded on first boot |
| `EGGMAN_ADMIN_PASS` | *(unset)* | Optional initial admin password seeded on first boot |

---

## 2. Installing & Launching the Desktop App (All OSs)

Install the **Desktop App** on every computer where you want real-time local folder synchronization. It runs as a standalone native app (`eggman-desktop`) from your OS Application Launcher — **no terminal or dev server needed**.

### Linux

- **Option 1 — Prebuilt Packages ([GitHub Releases](https://github.com/EggmanStudios5/EggmanSync/releases)):**
  - **Debian / Ubuntu / Linux Mint / Pop!_OS (`.deb`):**
    ```bash
    sudo apt install ./eggman-sync_*.deb
    ```
  - **Fedora / RHEL / openSUSE (`.rpm`):**
    ```bash
    sudo dnf install ./eggman-sync-*.rpm
    ```
  - **Universal Linux (`.AppImage`):**
    ```bash
    chmod +x Eggman*.AppImage && ./Eggman*.AppImage
    ```
- **Option 2 — Arch Linux (`PKGBUILD`):**
  ```bash
  cd desktop-app/installers/linux/arch && makepkg -si
  ```
- **Option 3 — One-Command Source Installer (GNOME, KDE Plasma, XFCE, Cosmic, Rofi, Wofi):**
  > Build prerequisites — Arch: `sudo pacman -S webkit2gtk-4.1 gtk3 openssl pkgconf rust nodejs npm` (optional tray support: `libayatana-appindicator`). Ubuntu/Debian: `sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf libssl-dev`.
  ```bash
  ./desktop-app/installers/linux/install.sh
  ```
  Installs `~/.local/bin/eggman-desktop`, icons, and `~/.local/share/applications/eggman-sync.desktop`. Launch **Eggman Sync** directly from your Application Launcher!
  *(To uninstall later while keeping local sync metadata: `./desktop-app/installers/linux/uninstall.sh`.)*

### Windows (10 / 11)

- **Option 1 — Prebuilt Installer ([GitHub Releases](https://github.com/EggmanStudios5/EggmanSync/releases)):**
  Download and run **`Eggman Sync_*_x64-setup.exe`** (NSIS installer) or **`.msi`**, then launch **Eggman Sync** from the **Windows Start Menu** or Desktop shortcut.
- **Option 2 — Build & Install from Source (PowerShell):**
  > Prerequisites: [Rust (MSVC)](https://rustup.rs/), [Node.js 22+](https://nodejs.org/), and Microsoft Edge WebView2 (preinstalled on Windows 10/11).
  ```powershell
  .\desktop-app\installers\windows\install.ps1
  ```

### macOS (11 Big Sur+)

- **Option 1 — Prebuilt Disk Image ([GitHub Releases](https://github.com/EggmanStudios5/EggmanSync/releases)):**
  Open **`Eggman Sync_*.dmg`**, drag **`Eggman Sync.app`** into **`/Applications`**, and launch **Eggman Sync** from **Spotlight** or **Launchpad**.
- **Option 2 — Build & Install from Source:**
  > Prerequisites: Xcode Command Line Tools (`xcode-select --install`), Rust, and Node.js 22+.
  ```bash
  ./desktop-app/installers/macos/install.sh
  ```

---

## 3. Connecting the Desktop App to Your Web App Server

1. **Set up your Web App server:** Open `http://localhost:8080` (or your server URL) in a browser and create your administrator account on first run.
2. *(Optional)* In the Web App, open **Settings → Device Sync Tokens** to generate a revocable **`egm_...`** token for your computer.
3. **Launch Eggman Sync** from your OS Application Launcher (Start Menu, Launchpad/Spotlight, or Linux App Launcher).
4. Enter your **Server Address** (e.g. `http://127.0.0.1:8080` or `https://sync.yourdomain.com`) and sign in using either **Username & Password** or **Device Token** (`egm_...`).
5. Go to **Settings → Synced Local Folders → Pick Local Folder to Sync**, choose a target workspace and local directory, and bidirectional real-time sync begins immediately.

---

## Developer Verification & Testing

```bash
# 1. Run Web App frontend unit tests & production build
npm --prefix web-app/frontend ci
npm --prefix web-app/frontend test
npm --prefix web-app/frontend run build

# 2. Run all Rust workspace tests (common, server integration, sync engine E2E, desktop)
cargo test --workspace

# 3. Run strict Clippy lints
cargo clippy --workspace --all-targets -- -D warnings

# 4. Build standalone release binaries (Desktop App + Web App Server)
cargo build --release -p eggman-desktop -p eggman-server
```

---

## License

[GNU AGPLv3](LICENSE) — Copyright (c) 2026 Eggman Studios.
