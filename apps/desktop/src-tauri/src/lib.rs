#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod commands;
pub mod state;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use eggman_core::{DaemonOptions, DefaultArtCraftBridge, SyncDaemon};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;
use tracing_subscriber::EnvFilter;

use crate::state::{DesktopAppState, DesktopSettings};

fn resolve_app_data_dir(app: &AppHandle) -> PathBuf {
    app.path()
        .app_data_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("eggman-sync-desktop"))
}

fn reveal_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Launches the Eggman Sync Tauri 2.0 desktop application with embedded `eggman-core`.
pub fn run() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("eggman_core=info,eggman_desktop_lib=info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            reveal_main_window(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--minimized"]),
        ))
        .setup(|app| {
            let data_dir = resolve_app_data_dir(app.handle());
            std::fs::create_dir_all(&data_dir)?;

            let settings = DesktopSettings::load_or_default(&data_dir);
            let db_path = data_dir.join("sync_state.db");
            let start_minimized = std::env::args().any(|arg| arg == "--minimized");
            let initial_token = if start_minimized {
                settings.auth_token.clone().unwrap_or_default()
            } else {
                String::new()
            };
            let mut opts = DaemonOptions::new(
                db_path,
                settings.device_name.clone(),
                initial_token.clone(),
            );
            opts.artcraft_config = settings.artcraft_config.clone();

            let bridge = Arc::new(DefaultArtCraftBridge::from_config(&opts.artcraft_config));
            let daemon = tauri::async_runtime::block_on(SyncDaemon::start(opts, bridge))?;
            let initially_paused = initial_token.trim().is_empty();
            if initially_paused {
                daemon.pause();
            }

            let open_item =
                MenuItem::with_id(app, "open", "Open Eggman Sync", true, None::<&str>)?;
            let toggle_pause_label = if initially_paused {
                "Resume Sync"
            } else {
                "Pause Sync"
            };
            let toggle_pause_item = MenuItem::with_id(
                app,
                "toggle_pause",
                toggle_pause_label,
                true,
                None::<&str>,
            )?;
            let quit_item =
                MenuItem::with_id(app, "quit", "Quit Eggman Sync", true, None::<&str>)?;

            let menu = Menu::with_items(app, &[&open_item, &toggle_pause_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::with_id("eggman-tray")
                .menu(&menu)
                .tooltip("Eggman Sync")
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => reveal_main_window(app),
                    "toggle_pause" => {
                        if let Some(state) = app.try_state::<DesktopAppState>() {
                            let next_paused = !state.daemon.is_paused();
                            if next_paused {
                                state.daemon.pause();
                            } else {
                                state.daemon.resume();
                            }
                            state.sync_tray_pause_label(next_paused);
                        }
                    }
                    "quit" => {
                        if let Some(state) = app.try_state::<DesktopAppState>() {
                            let _ = tauri::async_runtime::block_on(state.daemon.shutdown());
                        }
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        reveal_main_window(tray.app_handle());
                    }
                });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }

            let tray_available = match tray_builder.build(app) {
                Ok(_tray) => true,
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        "system tray unavailable on this desktop session; closing window will exit app"
                    );
                    false
                }
            };

            app.manage(DesktopAppState {
                daemon,
                data_dir,
                settings: RwLock::new(settings),
                tray_pause_item: RwLock::new(Some(toggle_pause_item)),
                tray_available: AtomicBool::new(tray_available),
            });

            if tray_available && start_minimized {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    if let Some(state) = window.try_state::<DesktopAppState>() {
                        if state.tray_available.load(Ordering::SeqCst) {
                            api.prevent_close();
                            let _ = window.hide();
                            return;
                        }
                        let _ = tauri::async_runtime::block_on(state.daemon.shutdown());
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_daemon_status,
            commands::pick_local_folder,
            commands::add_sync_folder,
            commands::remove_sync_folder,
            commands::set_sync_paused,
            commands::trigger_sync_now,
            commands::get_sync_queue,
            commands::get_local_conflicts,
            commands::resolve_local_conflict,
            commands::get_autostart_enabled,
            commands::set_autostart_enabled,
            commands::set_artcraft_config,
            commands::set_daemon_auth_token,
        ]);

    if let Err(err) = builder.run(tauri::generate_context!()) {
        tracing::error!(error = %err, "error while running Eggman Sync desktop application");
    }
}
