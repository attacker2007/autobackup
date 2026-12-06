pub mod commands;
pub mod db;
pub mod engine;
pub mod models;
pub mod plugins;
pub mod scheduler;
pub mod updater;
#[cfg(test)]
mod tests;

use crate::commands::AppState;
use crate::db::Database;
use crate::engine::nearby::NearbyManager;
use crate::engine::rcd::RcloneDaemon;
use crate::engine::session::SessionManager;
use crate::plugins::PluginHost;
use crate::scheduler::JobScheduler;
use crate::updater::UpdateManager;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tauri::{Emitter, Manager};

#[cfg(desktop)]
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    WindowEvent,
};

fn resolve_config_dir(app: &tauri::App) -> PathBuf {
    // Preserve v2 compatibility if running inside a workspace with existing ./config/rclone.conf
    if let Ok(cwd) = std::env::current_dir() {
        let local_cfg = cwd.join("config");
        if local_cfg.join("rclone.conf").is_file() {
            return local_cfg;
        }
        if let Some(parent) = cwd.parent() {
            let parent_cfg = parent.join("config");
            if parent_cfg.join("rclone.conf").is_file() {
                return parent_cfg;
            }
        }
    }

    app.path()
        .app_data_dir()
        .unwrap_or_else(|_| PathBuf::from("./config"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "autobackup=info".into()),
        )
        .try_init();

    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init());

    #[cfg(desktop)]
    {
        builder = builder
            .plugin(tauri_plugin_autostart::init(
                tauri_plugin_autostart::MacosLauncher::LaunchAgent,
                Some(vec!["--minimized"]),
            ))
            .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.show();
                    let _ = win.unminimize();
                    let _ = win.set_focus();
                }
            }));
    }

    builder
        .setup(|app| {
            let config_dir = resolve_config_dir(app);
            let _ = std::fs::create_dir_all(&config_dir);

            let db_path = config_dir.join("autobackup_v3.db");
            let rclone_conf = config_dir.join("rclone.conf");
            let resource_dir = app.path().resource_dir().ok();

            let db = Arc::new(Database::open(&db_path).expect("Failed to initialize SQLite DB"));
            let _ = db.recover_interrupted_runs();
            let daemon = RcloneDaemon::new(rclone_conf, resource_dir);
            let sessions = SessionManager::new(Arc::clone(&daemon));
            let plugins = PluginHost::new(&config_dir);
            let updater = UpdateManager::new();
            let nearby = NearbyManager::new();
            let scheduler = JobScheduler::new(
                Arc::clone(&db),
                Arc::clone(&daemon),
                Arc::clone(&sessions),
                Arc::clone(&plugins),
            );

            // Load plugins & start rclone daemon + background loops
            let daemon_bg = Arc::clone(&daemon);
            let sessions_bg = Arc::clone(&sessions);
            let scheduler_bg = Arc::clone(&scheduler);
            let db_bg = Arc::clone(&db);
            let plugins_bg = Arc::clone(&plugins);
            let updater_bg = Arc::clone(&updater);
            let app_handle = app.handle().clone();

            tauri::async_runtime::spawn(async move {
                scheduler_bg.set_app_handle(app_handle.clone()).await;
                scheduler_bg.reconcile_schedules().await;
                let _ = plugins_bg.reload().await;

                if let Err(err) = daemon_bg.start().await {
                    tracing::error!("Initial rclone daemon start failed: {err}");
                } else {
                    if let Ok(settings) = db_bg.get_settings() {
                        if !settings.global_bw_limit.is_empty() {
                            let _ = daemon_bg.set_bw_limit(&settings.global_bw_limit).await;
                        }
                    }
                }

                // 1. Background Scheduler Loop (5s on desktop; 30s on Android to preserve battery)
                let sched_loop = Arc::clone(&scheduler_bg);
                let daemon_watch = Arc::clone(&daemon_bg);
                tokio::spawn(async move {
                    let tick_secs = if cfg!(target_os = "android") { 30 } else { 5 };
                    loop {
                        let _ = daemon_watch.ensure_running().await;
                        sched_loop.tick_scheduled_jobs().await;
                        tokio::time::sleep(Duration::from_secs(tick_secs)).await;
                    }
                });

                // 2. Auto-verify all connected services immediately on open, then periodic keep-alive
                let sess_loop = Arc::clone(&sessions_bg);
                let db_sess = Arc::clone(&db_bg);
                let sess_handle = app_handle.clone();
                tokio::spawn(async move {
                    loop {
                        sess_loop.refresh_all_sessions().await;
                        let _ = sess_handle.emit("services:updated", serde_json::json!({}));
                        let mins = db_sess
                            .get_settings()
                            .map(|s| s.session_keepalive_mins.max(5))
                            .unwrap_or(30);
                        tokio::time::sleep(Duration::from_secs(u64::from(mins) * 60)).await;
                    }
                });

                // 3. Adaptive Live Stats Broadcaster (1s when transferring, 8s when idle)
                let daemon_stats = Arc::clone(&daemon_bg);
                let sched_stats = Arc::clone(&scheduler_bg);
                let stats_handle = app_handle.clone();
                tokio::spawn(async move {
                    loop {
                        let active_ids = sched_stats.active_job_ids().await;
                        let is_busy = !active_ids.is_empty();
                        let stats = daemon_stats.live_stats(active_ids).await;
                        let _ = stats_handle.emit("stats:live", &stats);
                        let idle_ms = if cfg!(target_os = "android") { 15000 } else { 8000 };
                        let sleep_ms = if is_busy { 1000 } else { idle_ms };
                        tokio::time::sleep(Duration::from_millis(sleep_ms)).await;
                    }
                });

                // 4. Background GitHub Auto-Update Loop (checks 15s after launch, then every 4 hours)
                let upd_loop = Arc::clone(&updater_bg);
                let db_upd = Arc::clone(&db_bg);
                let daemon_upd = Arc::clone(&daemon_bg);
                let sched_upd = Arc::clone(&scheduler_bg);
                let upd_handle = app_handle.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(15)).await;
                    loop {
                        let auto_enabled = db_upd
                            .get_settings()
                            .map(|s| s.auto_update)
                            .unwrap_or(true);
                        if let Ok(info) = upd_loop.check_for_updates(Some(&upd_handle)).await {
                            if info.has_update && auto_enabled && info.download_url.is_some() {
                                let _ = upd_loop
                                    .download_and_install(
                                        upd_handle.clone(),
                                        Arc::clone(&daemon_upd),
                                        Arc::clone(&sched_upd),
                                        false,
                                    )
                                    .await;
                            }
                        }
                        tokio::time::sleep(Duration::from_secs(4 * 60 * 60)).await;
                    }
                });
            });

            // Desktop System Tray + Background Close-to-Tray
            #[cfg(desktop)]
            {
                let show_item = MenuItem::with_id(app, "show", "Open AutoBackup", true, None::<&str>)?;
                let quit_item = MenuItem::with_id(app, "quit", "Quit AutoBackup", true, None::<&str>)?;
                let menu = Menu::with_items(app, &[&show_item, &quit_item])?;

                let tray_daemon = Arc::clone(&daemon);
                let _tray = TrayIconBuilder::new()
                    .icon(app.default_window_icon().unwrap().clone())
                    .tooltip("AutoBackup — Background Sync Engine")
                    .menu(&menu)
                    .show_menu_on_left_click(false)
                    .on_menu_event(move |app, event| match event.id.as_ref() {
                        "show" => {
                            if let Some(win) = app.get_webview_window("main") {
                                let _ = win.show();
                                let _ = win.unminimize();
                                let _ = win.set_focus();
                            }
                        }
                        "quit" => {
                            let d = Arc::clone(&tray_daemon);
                            tauri::async_runtime::block_on(async move {
                                d.shutdown().await;
                            });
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
                            let app = tray.app_handle();
                            if let Some(win) = app.get_webview_window("main") {
                                let _ = win.show();
                                let _ = win.unminimize();
                                let _ = win.set_focus();
                            }
                        }
                    })
                    .build(app)?;

                if let Some(win) = app.get_webview_window("main") {
                    let db_close = Arc::clone(&db);
                    let daemon_close = Arc::clone(&daemon);
                    let win_handle = win.clone();
                    win.on_window_event(move |event| {
                        if let WindowEvent::CloseRequested { api, .. } = event {
                            let bg = db_close
                                .get_settings()
                                .map(|s| s.run_in_background)
                                .unwrap_or(true);
                            if bg {
                                api.prevent_close();
                                let _ = win_handle.hide();
                            } else {
                                let d = Arc::clone(&daemon_close);
                                tauri::async_runtime::block_on(async move {
                                    d.shutdown().await;
                                });
                            }
                        }
                    });
                }
            }

            app.manage(AppState {
                db,
                daemon,
                sessions,
                scheduler,
                plugins,
                updater,
                nearby,
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_daemon_status,
            commands::restart_daemon,
            commands::get_live_stats,
            commands::list_jobs,
            commands::create_job,
            commands::update_job,
            commands::toggle_job,
            commands::delete_job,
            commands::run_job_now,
            commands::stop_job_now,
            commands::preview_job,
            commands::verify_job_integrity,
            commands::list_services,
            commands::create_service,
            commands::delete_service,
            commands::rename_service,
            commands::list_remote_entries,
            commands::download_from_remote,
            commands::check_service_session,
            commands::refresh_all_sessions,
            commands::authorize_service_oauth,
            commands::authorize_service_pkce,
            commands::create_crypt_vault,
            commands::export_pairing,
            commands::import_pairing,
            commands::start_nearby_share,
            commands::stop_nearby_share,
            commands::discover_nearby_devices,
            commands::import_from_nearby_device,
            commands::sync_full_from_nearby_device,
            commands::send_file_to_nearby_device,
            commands::get_nearby_peer_stats,
            commands::update_device_power_state,
            commands::sync_services_push,
            commands::sync_services_pull,
            commands::import_rclone_config,
            commands::get_analytics,
            commands::list_runs,
            commands::get_settings,
            commands::save_settings,
            commands::list_plugins,
            commands::toggle_plugin,
            commands::update_plugin_settings,
            commands::get_plugins_dir,
            commands::create_webhook_plugin,
            commands::test_webhook_plugin,
            commands::delete_plugin,
            commands::list_plugin_catalog,
            commands::install_catalog_plugin,
            commands::install_plugin_from_url,
            commands::install_plugin_from_file,
            commands::check_for_updates,
            commands::get_update_status,
            commands::install_update_now,
            commands::list_local_entries,
            commands::get_diagnostics_bundle,
            commands::open_external_url,
        ])
        .run(tauri::generate_context!())
        .expect("Error while running AutoBackup");
}
