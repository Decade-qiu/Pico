mod appearance;
mod collector;
mod config;
mod core_manager;
mod db;
mod discovery;
mod enhance;
mod ipc;
mod macos;
mod mihomo;
mod profiles;
mod state;
mod sysproxy_mgr;
mod system_monitor;
mod updater;

use crate::collector::engine::spawn_collector_loop;
use crate::config::load_or_init_settings;
use crate::macos::icon_scheme::handle_pico_icon_request;
use crate::macos::tray::setup_native_tray;
use crate::macos::window::show_or_create_main_window;
use crate::state::AppState;
use std::env;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::{Emitter, Manager, RunEvent};
use tauri_plugin_autostart::MacosLauncher;

pub fn maybe_run_script_worker() -> bool {
    if std::env::args().any(|arg| arg == "--pico-script-worker") {
        crate::enhance::run_worker_stdio();
        true
    } else {
        false
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "macos")]
    if sysproxy_mgr::crash_recovery::maybe_run() {
        return;
    }
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut app = tauri::Builder::default()
        .manage(macos::window::MainWindow::default())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--silent"]),
        ))
        .register_asynchronous_uri_scheme_protocol("pico-icon", handle_pico_icon_request)
        .setup(|app| {
            let (app_data_dir, lock) = match core_manager::storage::lock_root(
                &app.path().app_data_dir()?,
                env::var_os("PICO_DATA_DIR").map(Into::into),
            ) {
                Ok(locked) => locked,
                Err(e) if e == "instance_busy" => std::process::exit(0),
                Err(e) => return Err(e.into()),
            };
            app.manage(core_manager::storage::InstanceLock::new(lock));
            let (initial_settings, _) = load_or_init_settings(&app_data_dir);
            let state = AppState::new(app_data_dir, initial_settings);
            *state.core.bundle.write() = app.path().resource_dir()?.join("geo");
            app.manage(Arc::clone(&state));
            #[cfg(target_os = "macos")]
            app.handle()
                .plugin(tauri_plugin_updater::Builder::new().build())?;
            updater::init(app.handle(), &state);
            setup_native_tray(app.handle(), Arc::clone(&state))?;
            let mut changed = state.core.changed.subscribe();
            let events = app.handle().clone();
            let notify = state.clone();
            tauri::async_runtime::spawn(async move {
                while changed.changed().await.is_ok() {
                    crate::macos::tray::refresh_tray_presentation(&events, &notify);
                    let _ = events.emit_to("main", "pico://core-state", notify.core.status());
                }
            });
            let mut profiles_changed = profiles::CHANGES.subscribe();
            let profile_events = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                while profiles_changed.changed().await.is_ok() {
                    let _ = profile_events.emit_to(
                        "main",
                        "pico://profiles-updated",
                        profiles_changed.borrow_and_update().clone(),
                    );
                }
            });
            let mut sp_changed = state.sysproxy.changed.subscribe();
            let sp_events = app.handle().clone();
            let sp_notify = state.clone();
            tauri::async_runtime::spawn(async move {
                while sp_changed.changed().await.is_ok() {
                    crate::macos::tray::refresh_tray_presentation(&sp_events, &sp_notify);
                    let _ = sp_events.emit_to(
                        "main",
                        "pico://sysproxy-state",
                        sp_notify.sysproxy.status(),
                    );
                }
            });
            tauri::async_runtime::spawn(state.sysproxy.clone().run_guard_loop(state.clone()));
            tauri::async_runtime::spawn(state.clone().supervise());
            if core_manager::service::required() {
                tauri::async_runtime::spawn(state.clone().service_provider_loop());
            }
            tauri::async_runtime::spawn(crate::profiles::run_update_loop(state.clone()));
            #[cfg(unix)]
            {
                let signals = app.handle().clone();
                let signal_state = state.clone();
                tauri::async_runtime::spawn(async move {
                    use tokio::signal::unix::{signal, SignalKind};
                    if let (Ok(mut term), Ok(mut int)) = (
                        signal(SignalKind::terminate()),
                        signal(SignalKind::interrupt()),
                    ) {
                        tokio::select! {_=term.recv()=>{},_=int.recv()=>{}}
                        macos::tray::trigger_signal_exit(&signals, &signal_state);
                    }
                });
            }
            // A failed analytics migration must never prevent forwarding.
            spawn_collector_loop(Arc::clone(&state));
            system_monitor::spawn(app.handle().clone(), Arc::clone(&state));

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
            macos::window::set_editor_pending,
            updater::app_update,
            ipc::channels::subscribe_system_monitor,
            ipc::commands::open_log_view,
            ipc::commands::detach_log_view,
            ipc::commands::control_logs,
            ipc::commands::next_log_batch,
            ipc::commands::get_core_status,
            ipc::commands::manage_core_service,
            ipc::commands::manage_tun,
            ipc::commands::import_core_profile,
            ipc::commands::activate_profile,
            ipc::commands::list_profiles,
            // Editor sessions hold remote revisions until the matching close.
            ipc::commands::set_profile_editing,
            ipc::commands::read_profile_document,
            ipc::commands::save_profile_draft,
            ipc::commands::copy_profile_local,
            ipc::commands::preview_profile_change,
            ipc::commands::import_remote_profile,
            ipc::commands::import_local_profile_file,
            ipc::commands::update_profile,
            ipc::commands::update_profile_meta,
            ipc::commands::delete_profile,
            ipc::commands::preview_runtime_config,
            ipc::commands::read_active_runtime_yaml,
            ipc::commands::authorize_profile_script,
            ipc::commands::revoke_profile_script_authorization,
            ipc::commands::read_profile_workspace,
            ipc::commands::save_profile_workspace_draft,
            ipc::commands::preview_profile_workspace,
            ipc::commands::apply_profile_workspace,
            ipc::commands::test_profile_workspace_script,
            ipc::commands::test_profile_script,
            ipc::commands::activate_saved_profile,
            ipc::commands::get_geo_status,
            ipc::commands::update_geo,
            ipc::commands::restart_core,
            ipc::commands::clear_core_owner_conflict,
            ipc::commands::reclaim_core_owner_conflict,
            ipc::commands::leave_managed_core,
            ipc::commands::get_system_proxy_status,
            ipc::commands::cancel_system_proxy_pac_confirmation,
            ipc::commands::set_system_proxy,
            ipc::commands::restore_system_proxy,
            ipc::commands::reset_sysproxy_bypass,
            ipc::commands::get_settings,
            ipc::commands::save_settings,
            ipc::commands::apply_window_appearance,
            // Controller groups, probe history and provider metadata only.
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
                if !state.exit_ready.load(Ordering::SeqCst) {
                    api.prevent_exit();
                    if code.is_some() && !state.explicit_quit.load(Ordering::SeqCst) {
                        macos::tray::trigger_graceful_exit_or_restart(app_handle, &state, false);
                    }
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
