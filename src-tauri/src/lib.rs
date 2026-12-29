mod appearance;
mod collector;
mod config;
mod db;
mod discovery;
mod ipc;
mod macos;
mod mihomo;
mod state;
mod system_monitor;

use crate::collector::engine::spawn_collector_loop;
use crate::config::{load_or_init_settings, persist_settings};
use crate::discovery::discover_local_backends;
use crate::macos::icon_scheme::handle_pico_icon_request;
use crate::macos::tray::setup_native_tray;
use crate::macos::window::show_or_create_main_window;
use crate::state::AppState;
use std::env;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::{Manager, RunEvent};
use tauri_plugin_autostart::MacosLauncher;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut app = tauri::Builder::default()
        .manage(macos::window::MainWindow::default())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--silent"]),
        ))
        .register_uri_scheme_protocol("pico-icon", handle_pico_icon_request)
        .setup(|app| {
            let app_data_dir = match env::var("PICO_DATA_DIR") {
                Ok(dir) if !dir.trim().is_empty() => std::path::PathBuf::from(dir.trim()),
                _ => app.path().app_data_dir().map_err(|e| e.to_string())?,
            };
            let (initial_settings, is_first_run) = load_or_init_settings(&app_data_dir);
            let state = AppState::new(app_data_dir.clone(), initial_settings);

            // Ensure SQLite DB and schema exist immediately before any frontend IPC queries
            let _ = db::open_writer_connection(&state.db_path)?;

            app.manage(Arc::clone(&state));
            setup_native_tray(app.handle(), Arc::clone(&state))?;

            // Zero-config first launch auto-discovery
            if is_first_run {
                let state_boot = Arc::clone(&state);
                tauri::async_runtime::spawn(async move {
                    let found = discover_local_backends().await;
                    if let Some(best) = found.into_iter().find(|b| b.reachable) {
                        let mut current = state_boot.settings.write();
                        let mut next = current.clone();
                        next.controller_url = best.controller_url;
                        next.socket_path = best.socket_path;
                        next.secret = best.secret;
                        if let Err(err) = persist_settings(&state_boot.app_data_dir, &next) {
                            eprintln!("[pico] could not persist discovered controller: {err}");
                        }
                        state_boot.invalidate_switch_check_on_reconnect();
                        *current = next.clone();
                        let _ = state_boot.settings_tx.send(next);
                    }
                });
            }

            system_monitor::spawn(app.handle().clone(), Arc::clone(&state));
            spawn_collector_loop(app.handle().clone(), Arc::clone(&state));

            let silent_launch = env::args().any(|a| a == "--silent");
            if !silent_launch {
                show_or_create_main_window(app.handle())?;
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // Overview and both drill-downs share the same live window and filters.
            ipc::commands::get_overview_snapshot,
            ipc::commands::get_history_overview,
            ipc::commands::get_history_dimension_page,
            ipc::commands::inspect_time_bucket,
            ipc::commands::get_entity_profile,
            ipc::commands::get_routing_audit,
            ipc::commands::get_routing_audit_detail,
            ipc::commands::validate_custom_range,
            ipc::commands::get_domain_children,
            ipc::commands::get_app_processes,
            ipc::commands::get_storage_stats,
            ipc::commands::compact_database,
            ipc::commands::clear_icon_cache,
            ipc::commands::open_data_dir,
            ipc::commands::test_controller_connection,
            ipc::commands::close_connections,
            ipc::commands::discover_controllers,
            ipc::commands::get_system_capabilities,
            ipc::commands::set_process_monitor,
            ipc::commands::set_process_query,
            ipc::commands::take_pending_navigation,
            ipc::commands::get_window_session,
            ipc::commands::save_window_session,
            ipc::commands::main_window_ready,
            ipc::channels::subscribe_system_monitor,
            ipc::commands::get_settings,
            ipc::commands::save_settings,
            ipc::commands::apply_window_appearance,
            ipc::commands::get_proxies_snapshot,
            ipc::commands::set_proxy_mode,
            ipc::commands::select_proxy_node,
            ipc::commands::inspect_switch_connections,
            ipc::commands::close_switch_connections,
            ipc::commands::dismiss_switch_check,
            ipc::commands::list_saved_views,
            ipc::commands::save_saved_view,
            ipc::commands::delete_saved_view,
            ipc::commands::resolve_saved_view_chips,
            ipc::commands::quick_search_entities,
            ipc::commands::test_proxy_delay,
            ipc::commands::test_group_delay,
            ipc::commands::update_proxy_provider,
            ipc::commands::refresh_profile_userinfo,
            ipc::commands::open_clash_client,
            ipc::channels::subscribe_realtime_wave,
            ipc::channels::subscribe_connections_view,
            ipc::channels::unsubscribe_stream,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Pico Tauri application");

    // Silent launch stays strictly in the menu bar without showing a Dock icon on macOS
    #[cfg(target_os = "macos")]
    if env::args().any(|a| a == "--silent") {
        app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    }

    app.run(|app_handle, event| match event {
        // Headless resident mode: keep process alive in the menu bar unless explicitly quit or restarted.
        RunEvent::ExitRequested { api, code, .. } => {
            if let Some(state) = app_handle.try_state::<Arc<AppState>>() {
                if !state.explicit_quit.load(Ordering::SeqCst) && code.is_none() {
                    api.prevent_exit();
                }
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen {
            has_visible_windows,
            ..
        } if !has_visible_windows => {
            let _ = show_or_create_main_window(app_handle);
        }
        _ => {}
    });
}
