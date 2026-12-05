# Eggman Sync — Desktop App (`desktop-app/`)

This directory contains the **standalone native Desktop App** (`eggman-desktop`) for Linux, Windows, and macOS:

- **[`src-tauri/`](src-tauri/):** Tauri 2.0 native shell embedding the `eggman-core` real-time folder sync daemon, single-instance window activation, native folder picker, system tray integration (with automatic windowed fallback when no tray host is present), and Launch at Login.
- **[`installers/`](installers/):** Native installer scripts and package recipes for Linux, Windows, and macOS.

> Looking to host the cloud server and browser portal? See **[`../web-app/`](../web-app/)**.

---

## Installing the Desktop App Across All Operating Systems

### Linux

- **Debian / Ubuntu / Mint / Pop!_OS (`.deb` from [Releases](https://github.com/EggmanStudios5/EggmanSync/releases)):**
  ```bash
  sudo apt install ./eggman-sync_*.deb
  ```
- **Fedora / RHEL / openSUSE (`.rpm` from [Releases](https://github.com/EggmanStudios5/EggmanSync/releases)):**
  ```bash
  sudo dnf install ./eggman-sync-*.rpm
  ```
- **Universal `.AppImage` ([Releases](https://github.com/EggmanStudios5/EggmanSync/releases)):**
  ```bash
  chmod +x Eggman*.AppImage && ./Eggman*.AppImage
  ```
- **Arch Linux (`PKGBUILD`):**
  ```bash
  cd desktop-app/installers/linux/arch && makepkg -si
  ```
- **Build & Install Locally into Application Launcher (from repo root):**
  ```bash
  ./desktop-app/installers/linux/install.sh
  ```
  *(Pass `--rebuild` after pulling updates, or run `./desktop-app/installers/linux/uninstall.sh` to remove.)*

### Windows (10 / 11)

- **Prebuilt Installer ([Releases](https://github.com/EggmanStudios5/EggmanSync/releases)):**
  Run **`Eggman Sync_*_x64-setup.exe`** (NSIS) or **`.msi`**, then launch **Eggman Sync** from the **Windows Start Menu**.
- **Build & Install Locally (PowerShell, from repo root):**
  ```powershell
  .\desktop-app\installers\windows\install.ps1
  ```

### macOS (11 Big Sur+)

- **Prebuilt `.dmg` ([Releases](https://github.com/EggmanStudios5/EggmanSync/releases)):**
  Open **`Eggman Sync_*.dmg`**, drag **`Eggman Sync.app`** to **`/Applications`**, and launch from **Spotlight** or **Launchpad**.
- **Build & Install Locally (from repo root):**
  ```bash
  ./desktop-app/installers/macos/install.sh
  ```

---

## First Launch

1. Open **Eggman Sync** from your OS Application Launcher — it starts straight on the login screen without making any network requests until you connect.
2. Enter your **Server Address** (for example `http://127.0.0.1:8080` or `https://sync.yourdomain.com`).
3. Sign in with **Username & Password** or switch to **Device Token** and paste an `egm_...` token generated in the Web App.
4. Go to **Settings → Synced Local Folders → Pick Local Folder to Sync** to link local folders to cloud workspaces.
