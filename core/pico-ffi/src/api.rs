use crate::request::{dispatch_async, dispatch_sync, PicoRequestCallback};
use pico_core::api;
use serde::de::DeserializeOwned;
use serde::Deserialize;

fn parse_json<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, String> {
    serde_json::from_slice(bytes).map_err(|_| "invalid_json".to_string())
}

macro_rules! ffi_async_json {
    ($c_name:ident, $cancellable:expr, $req_ty:ty, |$slot:ident, $req:ident| $body:expr) => {
        #[no_mangle]
        pub extern "C" fn $c_name(
            handle: u64,
            request_id: u64,
            input_ptr: *const u8,
            input_len: usize,
            cb: PicoRequestCallback,
        ) -> i32 {
            dispatch_async(
                handle,
                request_id,
                input_ptr,
                input_len,
                cb,
                $cancellable,
                |$slot, bytes| async move {
                    let $req: $req_ty = parse_json(&bytes)?;
                    $body
                },
            )
        }
    };
}

macro_rules! ffi_async_no_input {
    ($c_name:ident, $cancellable:expr, |$slot:ident| $body:expr) => {
        #[no_mangle]
        pub extern "C" fn $c_name(
            handle: u64,
            request_id: u64,
            input_ptr: *const u8,
            input_len: usize,
            cb: PicoRequestCallback,
        ) -> i32 {
            dispatch_async(
                handle,
                request_id,
                input_ptr,
                input_len,
                cb,
                $cancellable,
                |$slot, _bytes| async move { $body },
            )
        }
    };
}

macro_rules! ffi_sync_json {
    ($c_name:ident, $req_ty:ty, |$slot:ident, $req:ident| $body:expr) => {
        #[no_mangle]
        pub extern "C" fn $c_name(
            handle: u64,
            request_id: u64,
            input_ptr: *const u8,
            input_len: usize,
            cb: PicoRequestCallback,
        ) -> i32 {
            dispatch_sync(
                handle,
                request_id,
                input_ptr,
                input_len,
                cb,
                |$slot, bytes| {
                    let $req: $req_ty = parse_json(&bytes)?;
                    $body
                },
            )
        }
    };
}

macro_rules! ffi_sync_no_input {
    ($c_name:ident, |$slot:ident| $body:expr) => {
        #[no_mangle]
        pub extern "C" fn $c_name(
            handle: u64,
            request_id: u64,
            input_ptr: *const u8,
            input_len: usize,
            cb: PicoRequestCallback,
        ) -> i32 {
            dispatch_sync(
                handle,
                request_id,
                input_ptr,
                input_len,
                cb,
                |$slot, _bytes| $body,
            )
        }
    };
}

// --- Host Tray & Pause Helpers ---

#[no_mangle]
pub extern "C" fn pico_set_paused(
    handle: u64,
    request_id: u64,
    paused: bool,
    cb: PicoRequestCallback,
) -> i32 {
    dispatch_sync(
        handle,
        request_id,
        std::ptr::null(),
        0,
        cb,
        move |slot, _| Ok(slot.core.set_paused(paused)),
    )
}

#[no_mangle]
pub extern "C" fn pico_get_tray_snapshot(
    handle: u64,
    request_id: u64,
    cb: PicoRequestCallback,
) -> i32 {
    dispatch_sync(handle, request_id, std::ptr::null(), 0, cb, |slot, _| {
        Ok(slot.core.tray_snapshot())
    })
}

// --- Wrapper input structs for single-argument JSON calls ---

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RetryInput {
    #[serde(default)]
    retry: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ViewIdInput {
    view: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GenerationInput {
    generation: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UidInput {
    uid: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IdInput {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChipsInput {
    chips: Vec<pico_core::db::saved_views::SavedFilterChip>,
}

// --- 1. Statistics & Time Series (5) ---

ffi_async_json!(
    pico_get_overview_snapshot,
    true,
    api::OverviewSnapshotParams,
    |slot, req| api::get_overview_snapshot(&slot.core.state, req).await
);

ffi_async_json!(
    pico_get_history_overview,
    true,
    pico_core::db::history::HistoryOverviewRequest,
    |slot, req| api::get_history_overview(&slot.core.state, req).await
);

ffi_async_json!(
    pico_get_history_dimension_page,
    true,
    pico_core::db::history::HistoryDimensionPageRequest,
    |slot, req| api::get_history_dimension_page(&slot.core.state, req).await
);

ffi_async_json!(
    pico_inspect_time_bucket,
    true,
    pico_core::db::history::BucketInspectRequest,
    |slot, req| api::inspect_time_bucket(&slot.core.state, req).await
);

ffi_sync_json!(
    pico_validate_custom_range,
    api::ValidateCustomRangeParams,
    |_slot, req| Ok(api::validate_custom_range(req))
);

// --- 2. Entities & Routing Audit (5) ---

ffi_async_json!(
    pico_get_entity_profile,
    true,
    pico_core::db::routing::EntityProfileRequest,
    |slot, req| api::get_entity_profile(&slot.core.state, req).await
);

ffi_async_json!(
    pico_get_routing_audit,
    true,
    pico_core::db::routing::RoutingAuditRequest,
    |slot, req| api::get_routing_audit(&slot.core.state, req).await
);

ffi_async_json!(
    pico_get_routing_audit_detail,
    true,
    api::RoutingAuditDetailParams,
    |slot, req| api::get_routing_audit_detail(&slot.core.state, req).await
);

ffi_async_json!(
    pico_get_domain_children,
    true,
    api::DomainChildrenParams,
    |slot, req| api::get_domain_children(&slot.core.state, req).await
);

ffi_async_json!(
    pico_get_app_processes,
    true,
    api::AppProcessesParams,
    |slot, req| api::get_app_processes(&slot.core.state, req).await
);

// --- 3. Storage (3) ---

ffi_async_no_input!(pico_get_storage_stats, true, |slot| {
    api::get_storage_stats(&slot.core.state).await
});

ffi_async_no_input!(pico_compact_database, false, |slot| {
    api::compact_database(&slot.core.state).await
});

ffi_async_no_input!(pico_clear_icon_cache, false, |slot| {
    api::clear_icon_cache(&slot.core.state).await
});

// --- 4. External Controller & Connections (3) ---

ffi_async_json!(
    pico_test_controller_connection,
    true,
    api::TestControllerParams,
    |slot, req| api::test_controller_connection(&slot.core.state, req).await
);

ffi_async_no_input!(pico_discover_controllers, true, |slot| {
    api::discover_controllers(&slot.core.state).await
});

ffi_async_json!(
    pico_close_connections,
    false,
    api::CloseConnectionsParams,
    |slot, req| api::close_connections(&slot.core.state, req).await
);

// --- 5. System Monitor Panel Controls (3) ---

ffi_async_json!(
    pico_get_system_capabilities,
    true,
    RetryInput,
    |slot, req| api::get_system_capabilities(&slot.core.state, req.retry).await
);

ffi_sync_json!(
    pico_set_process_monitor,
    api::SetProcessMonitorParams,
    |slot, req| api::set_process_monitor(&slot.core.state, req)
);

ffi_sync_json!(
    pico_set_process_query,
    api::SetProcessQueryParams,
    |slot, req| api::set_process_query(&slot.core.state, req)
);

// --- 6. Logs Pull + ACK (4) ---

ffi_sync_no_input!(pico_open_log_view, |slot| {
    api::open_log_view(&slot.core.state)
});

ffi_sync_json!(pico_detach_log_view, ViewIdInput, |slot, req| {
    api::detach_log_view(&slot.core.state, req.view)
});

ffi_sync_json!(pico_control_logs, api::ControlLogsParams, |slot, req| {
    api::control_logs(&slot.core.state, slot.core.runtime_handle(), req)
});

ffi_async_json!(
    pico_next_log_batch,
    true,
    pico_core::mihomo::logs::Cursor,
    |slot, req| api::next_log_batch(&slot.core.state, req).await
);

// --- 7. Core, TUN, Geo & Ownership (11) ---

ffi_sync_no_input!(pico_get_core_status, |slot| {
    api::get_core_status(&slot.core.state)
});

ffi_async_json!(pico_manage_tun, false, api::ManageTunParams, |slot, req| {
    api::manage_tun(&slot.core.state, req).await
});

ffi_async_json!(
    pico_import_core_profile,
    false,
    api::ImportCoreProfileParams,
    |slot, req| api::import_core_profile(&slot.core.state, req).await
);

ffi_async_json!(
    pico_activate_profile,
    false,
    api::ActivateProfileParams,
    |slot, req| api::activate_profile(&slot.core.state, req).await
);

ffi_async_no_input!(pico_read_active_runtime_yaml, true, |slot| {
    api::read_active_runtime_yaml(&slot.core.state).await
});

ffi_sync_no_input!(pico_get_geo_status, |slot| {
    api::get_geo_status(&slot.core.state)
});

ffi_async_json!(pico_update_geo, false, GenerationInput, |slot, req| {
    api::update_geo(&slot.core.state, req.generation).await
});

ffi_async_json!(
    pico_restart_core,
    false,
    api::RestartCoreParams,
    |slot, req| api::restart_core(&slot.core.state, req).await
);

ffi_async_json!(
    pico_clear_core_owner_conflict,
    false,
    GenerationInput,
    |slot, req| api::clear_core_owner_conflict(&slot.core.state, req.generation).await
);

ffi_async_json!(
    pico_reclaim_core_owner_conflict,
    false,
    GenerationInput,
    |slot, req| api::reclaim_core_owner_conflict(&slot.core.state, req.generation).await
);

ffi_async_json!(
    pico_leave_managed_core,
    false,
    api::LeaveManagedCoreParams,
    |slot, req| api::leave_managed_core(&slot.core.state, req).await
);

// --- 8. Profiles, Editing, Workspaces & Script Authorization (21) ---

ffi_async_no_input!(pico_list_profiles, true, |slot| {
    api::list_profiles(&slot.core.state).await
});

ffi_async_json!(
    pico_activate_saved_profile,
    false,
    api::ActivateSavedProfileParams,
    |slot, req| api::activate_saved_profile(&slot.core.state, req).await
);

ffi_async_json!(
    pico_set_profile_editing,
    false,
    api::SetProfileEditingParams,
    |slot, req| api::set_profile_editing(&slot.core.state, req).await
);

ffi_async_json!(pico_read_profile_document, true, UidInput, |slot, req| {
    api::read_profile_document(&slot.core.state, req.uid).await
});

ffi_async_json!(
    pico_save_profile_draft,
    false,
    api::SaveProfileDraftParams,
    |slot, req| api::save_profile_draft(&slot.core.state, req).await
);

ffi_async_json!(
    pico_copy_profile_local,
    false,
    api::CopyProfileLocalParams,
    |slot, req| api::copy_profile_local(&slot.core.state, req).await
);

ffi_async_json!(
    pico_preview_profile_change,
    true,
    api::PreviewProfileChangeParams,
    |slot, req| api::preview_profile_change(&slot.core.state, req).await
);

ffi_async_json!(
    pico_import_remote_profile,
    false,
    api::ImportRemoteProfileParams,
    |slot, req| api::import_remote_profile(&slot.core.state, req).await
);

ffi_async_json!(
    pico_import_local_profile_file,
    false,
    api::ImportLocalProfileFileParams,
    |slot, req| api::import_local_profile_file(&slot.core.state, req).await
);

ffi_async_json!(
    pico_update_profile,
    false,
    api::UpdateProfileParams,
    |slot, req| api::update_profile(&slot.core.state, req).await
);

ffi_async_json!(
    pico_update_profile_meta,
    false,
    api::UpdateProfileMetaParams,
    |slot, req| api::update_profile_meta(&slot.core.state, req).await
);

ffi_async_json!(
    pico_delete_profile,
    false,
    api::DeleteProfileParams,
    |slot, req| api::delete_profile(&slot.core.state, req).await
);

ffi_async_json!(
    pico_preview_runtime_config,
    true,
    api::PreviewRuntimeConfigParams,
    |slot, req| api::preview_runtime_config(&slot.core.state, req).await
);

ffi_async_json!(
    pico_authorize_profile_script,
    false,
    api::AuthorizeProfileScriptParams,
    |slot, req| api::authorize_profile_script(&slot.core.state, req).await
);

ffi_async_json!(
    pico_revoke_profile_script_authorization,
    false,
    api::RevokeProfileScriptAuthParams,
    |slot, req| api::revoke_profile_script_authorization(&slot.core.state, req).await
);

ffi_async_json!(pico_test_profile_script, true, UidInput, |slot, req| {
    api::test_profile_script(&slot.core.state, req.uid).await
});

ffi_async_json!(
    pico_read_profile_workspace,
    true,
    api::ReadProfileWorkspaceParams,
    |slot, req| api::read_profile_workspace(&slot.core.state, req).await
);

ffi_async_json!(
    pico_save_profile_workspace_draft,
    false,
    pico_core::profiles::DraftSaveRequest,
    |slot, req| api::save_profile_workspace_draft(&slot.core.state, req).await
);

ffi_async_json!(
    pico_preview_profile_workspace,
    true,
    api::PreviewProfileWorkspaceParams,
    |slot, req| api::preview_profile_workspace(&slot.core.state, req).await
);

ffi_async_json!(
    pico_apply_profile_workspace,
    false,
    api::ApplyProfileWorkspaceParams,
    |slot, req| api::apply_profile_workspace(&slot.core.state, req).await
);

ffi_async_json!(
    pico_test_profile_workspace_script,
    true,
    api::TestProfileWorkspaceScriptParams,
    |slot, req| api::test_profile_workspace_script(&slot.core.state, req).await
);

// --- 9. System Proxy (5) ---

ffi_async_no_input!(pico_get_system_proxy_status, true, |slot| {
    api::get_system_proxy_status(&slot.core.state).await
});

ffi_async_no_input!(pico_cancel_system_proxy_pac_confirmation, false, |slot| {
    api::cancel_system_proxy_pac_confirmation(&slot.core.state).await
});

ffi_async_json!(
    pico_set_system_proxy,
    false,
    api::SetSystemProxyParams,
    |slot, req| api::set_system_proxy(&slot.core.state, req).await
);

ffi_async_json!(
    pico_restore_system_proxy,
    false,
    api::RestoreSystemProxyParams,
    |slot, req| api::restore_system_proxy(&slot.core.state, req).await
);

ffi_async_json!(
    pico_reset_sysproxy_bypass,
    false,
    GenerationInput,
    |slot, req| api::reset_sysproxy_bypass(&slot.core.state, req.generation).await
);

// --- 10. Settings (2) ---

ffi_sync_no_input!(pico_get_settings, |slot| {
    api::get_settings(&slot.core.state)
});

ffi_async_json!(
    pico_save_settings,
    false,
    api::SaveSettingsParams,
    |slot, req| api::save_settings(&slot.core.state, req).await
);

// --- 11. Proxies, Switch Check, Delay & Providers (9) ---

ffi_async_no_input!(pico_get_proxies_snapshot, true, |slot| {
    api::get_proxies_snapshot(&slot.core.state).await
});

ffi_async_json!(
    pico_set_proxy_mode,
    false,
    api::SetProxyModeParams,
    |slot, req| api::set_proxy_mode(&slot.core.state, req).await
);

ffi_async_json!(
    pico_select_proxy_node,
    false,
    api::SelectProxyNodeParams,
    |slot, req| api::select_proxy_node(&slot.core.state, req).await
);

ffi_async_no_input!(pico_inspect_switch_connections, true, |slot| {
    api::inspect_switch_connections(&slot.core.state).await
});

ffi_async_json!(
    pico_close_switch_connections,
    false,
    api::CloseSwitchConnectionsParams,
    |slot, req| api::close_switch_connections(&slot.core.state, req).await
);

ffi_sync_no_input!(pico_dismiss_switch_check, |slot| {
    api::dismiss_switch_check(&slot.core.state);
    Ok(())
});

ffi_async_json!(
    pico_test_proxy_delay,
    true,
    api::TestProxyDelayParams,
    |slot, req| api::test_proxy_delay(&slot.core.state, req).await
);

ffi_async_json!(
    pico_test_group_delay,
    true,
    api::TestGroupDelayParams,
    |slot, req| api::test_group_delay(&slot.core.state, req).await
);

ffi_async_json!(
    pico_update_proxy_provider,
    false,
    api::UpdateProxyProviderParams,
    |slot, req| api::update_proxy_provider(&slot.core.state, req).await
);

// --- 12. Saved Views & Quick Search (5) ---

ffi_async_no_input!(pico_list_saved_views, true, |slot| {
    api::list_saved_views(&slot.core.state).await
});

ffi_async_json!(
    pico_save_saved_view,
    false,
    pico_core::db::saved_views::SavedViewDto,
    |slot, req| api::save_saved_view(&slot.core.state, req).await
);

ffi_async_json!(pico_delete_saved_view, false, IdInput, |slot, req| {
    api::delete_saved_view(&slot.core.state, req.id).await
});

ffi_async_json!(
    pico_resolve_saved_view_chips,
    true,
    ChipsInput,
    |slot, req| api::resolve_saved_view_chips(&slot.core.state, req.chips).await
);

ffi_async_json!(
    pico_quick_search_entities,
    true,
    api::QuickSearchParams,
    |slot, req| api::quick_search_entities(&slot.core.state, req).await
);
