#ifndef PICO_FFI_H
#define PICO_FFI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define PICO_ABI_VERSION_V1 1u

/* Fixed-width FFI status codes */
typedef enum PicoStatus {
    PICO_STATUS_OK                  =  0,
    PICO_STATUS_ACCEPTED            =  1,
    PICO_STATUS_INVALID_ARG         = -1,
    PICO_STATUS_INVALID_HANDLE      = -2,
    PICO_STATUS_ALREADY_INITIALIZED = -3,
    PICO_STATUS_INSTANCE_BUSY       = -4,
    PICO_STATUS_USE_DEV_ISOLATED    = -5,
    PICO_STATUS_UNSAFE_DATA_DIR     = -6,
    PICO_STATUS_SHUTTING_DOWN       = -7,
    PICO_STATUS_NOT_STARTED         = -8,
    PICO_STATUS_SHUTDOWN_REQUIRED   = -9,
    PICO_STATUS_BUSINESS_ERROR      = -10,
    PICO_STATUS_CANCELLED           = -11,
    PICO_STATUS_INTERNAL_PANIC      = -12,
    PICO_STATUS_HIDDEN              = -13,
    PICO_STATUS_STALE               = -14,
    PICO_STATUS_ABI_MISMATCH        = -15,
    PICO_STATUS_RUNTIME_ERROR       = -16
} PicoStatus;

/* Panel lifecycle event kinds */
typedef enum PicoPanelEventKind {
    PICO_PANEL_FOREGROUND = 0,
    PICO_PANEL_BLUR       = 1,
    PICO_PANEL_HIDE       = 2,
    PICO_PANEL_CLOSE      = 3,
    PICO_PANEL_WAKE       = 4
} PicoPanelEventKind;

/* Graceful shutdown reason codes */
typedef enum PicoShutdownReason {
    PICO_SHUTDOWN_USER_QUIT = 0,
    PICO_SHUTDOWN_RESTART   = 1,
    PICO_SHUTDOWN_UPDATE    = 2,
    PICO_SHUTDOWN_SIGNAL    = 3
} PicoShutdownReason;

/* Fixed-width routing mode in PicoWaveTickV1 */
typedef enum PicoRoutingMode {
    PICO_MODE_UNKNOWN = 0,
    PICO_MODE_RULE    = 1,
    PICO_MODE_DIRECT  = 2,
    PICO_MODE_GLOBAL  = 3
} PicoRoutingMode;

/* Fixed-layout 1 Hz realtime wave tick passed by value across C ABI (80 bytes, align 8) */
typedef struct PicoWaveTickV1 {
    int64_t  ts;
    uint64_t up_rate;
    uint64_t down_rate;
    uint64_t today_proxy_up;
    uint64_t today_proxy_down;
    uint64_t today_direct_up;
    uint64_t today_direct_down;
    uint64_t active_conns;
    uint64_t core_memory_bytes;
    uint8_t  connected;
    uint8_t  backend_mode;
    uint8_t  find_process_off;
    uint8_t  _reserved[5];
} PicoWaveTickV1;

#if defined(__STDC_VERSION__) && __STDC_VERSION__ >= 201112L
_Static_assert(sizeof(PicoWaveTickV1) == 80, "PicoWaveTickV1 size must be 80 bytes");
_Static_assert(_Alignof(PicoWaveTickV1) == 8, "PicoWaveTickV1 alignment must be 8 bytes");
_Static_assert(offsetof(PicoWaveTickV1, ts) == 0, "ts offset");
_Static_assert(offsetof(PicoWaveTickV1, up_rate) == 8, "up_rate offset");
_Static_assert(offsetof(PicoWaveTickV1, down_rate) == 16, "down_rate offset");
_Static_assert(offsetof(PicoWaveTickV1, today_proxy_up) == 24, "today_proxy_up offset");
_Static_assert(offsetof(PicoWaveTickV1, today_proxy_down) == 32, "today_proxy_down offset");
_Static_assert(offsetof(PicoWaveTickV1, today_direct_up) == 40, "today_direct_up offset");
_Static_assert(offsetof(PicoWaveTickV1, today_direct_down) == 48, "today_direct_down offset");
_Static_assert(offsetof(PicoWaveTickV1, active_conns) == 56, "active_conns offset");
_Static_assert(offsetof(PicoWaveTickV1, core_memory_bytes) == 64, "core_memory_bytes offset");
_Static_assert(offsetof(PicoWaveTickV1, connected) == 72, "connected offset");
_Static_assert(offsetof(PicoWaveTickV1, backend_mode) == 73, "backend_mode offset");
_Static_assert(offsetof(PicoWaveTickV1, find_process_off) == 74, "find_process_off offset");
#endif

/* Borrowed-view callbacks: pointers are valid ONLY during the callback invocation.
 * Callers must copy bytes before returning or crossing thread boundaries. */
typedef void (*PicoHostEventCallback)(
    uint64_t handle,
    const uint8_t *json_ptr,
    size_t json_len
);

typedef void (*PicoInitResultCallback)(
    uint64_t init_token,
    int32_t status,
    uint64_t handle,
    const uint8_t *json_ptr,
    size_t json_len
);

typedef void (*PicoRequestCallback)(
    uint64_t handle,
    uint64_t request_id,
    int32_t status,
    const uint8_t *code_ptr,
    size_t code_len,
    const uint8_t *payload_ptr,
    size_t payload_len
);

typedef void (*PicoStreamInitCallback)(
    uint64_t handle,
    uint64_t sub_id,
    int32_t status,
    const uint8_t *json_ptr,
    size_t json_len
);

typedef void (*PicoWaveTickCallback)(
    uint64_t handle,
    uint64_t sub_id,
    PicoWaveTickV1 tick
);

typedef void (*PicoJsonStreamCallback)(
    uint64_t handle,
    uint64_t sub_id,
    const uint8_t *json_ptr,
    size_t json_len
);

typedef void (*PicoStreamEndCallback)(
    uint64_t handle,
    uint64_t sub_id,
    int32_t status,
    const uint8_t *reason_ptr,
    size_t reason_len
);

typedef void (*PicoShutdownCallback)(
    uint64_t handle,
    uint64_t round_id,
    int32_t status,
    const uint8_t *json_ptr,
    size_t json_len
);

/* --- Process Lifecycle, Worker & Control --- */
uint32_t pico_abi_version(void);
int32_t  pico_core_link_probe(void);
int32_t  pico_run_script_worker_stdio(void);

int32_t pico_init(
    uint64_t init_token,
    const uint8_t *config_json_ptr,
    size_t config_json_len,
    PicoHostEventCallback event_cb,
    PicoInitResultCallback init_cb
);
int32_t pico_start_background(uint64_t handle);
int32_t pico_cancel(uint64_t handle, uint64_t request_id);
int32_t pico_set_panel_state(
    uint64_t handle,
    uint64_t window_generation,
    uint64_t action_seq,
    uint32_t event_kind
);
int32_t pico_notify_system_wake(uint64_t handle);
int32_t pico_set_paused(
    uint64_t handle,
    uint64_t request_id,
    bool paused,
    PicoRequestCallback cb
);
int32_t pico_get_tray_snapshot(
    uint64_t handle,
    uint64_t request_id,
    PicoRequestCallback cb
);
int32_t pico_begin_graceful_shutdown(
    uint64_t handle,
    uint64_t round_id,
    uint32_t reason,
    PicoShutdownCallback cb
);
int32_t pico_destroy(uint64_t handle);

/* Read-only diagnostics & strictly isolated test hooks */
uint64_t pico_real_os_write_count(void);
uint64_t pico_pending_request_count(uint64_t handle);
uint64_t pico_active_stream_count(uint64_t handle);
int32_t pico_inject_simulated_fault(uint64_t handle, uint32_t kind);

/* --- Bounded Push Streams & Unsubscribe --- */
int32_t pico_subscribe_wave(
    uint64_t handle,
    uint64_t sub_id,
    bool include_history,
    PicoStreamInitCallback init_cb,
    PicoWaveTickCallback tick_cb,
    PicoStreamEndCallback end_cb
);
int32_t pico_subscribe_conns(
    uint64_t handle,
    uint64_t sub_id,
    const uint8_t *query_json_ptr,
    size_t query_json_len,
    PicoJsonStreamCallback frame_cb,
    PicoStreamEndCallback end_cb
);
int32_t pico_subscribe_monitor(
    uint64_t handle,
    uint64_t sub_id,
    PicoStreamInitCallback init_cb,
    PicoJsonStreamCallback frame_cb,
    PicoStreamEndCallback end_cb
);
int32_t pico_unsubscribe(uint64_t handle, uint64_t sub_id);

/* --- 76 Explicit Statically-Bound Business Capabilities --- */
#define PICO_DECLARE_API(fn_name) \
    int32_t fn_name( \
        uint64_t handle, \
        uint64_t request_id, \
        const uint8_t *input_ptr, \
        size_t input_len, \
        PicoRequestCallback cb \
    )

/* Statistics & Time Series (5) */
PICO_DECLARE_API(pico_get_overview_snapshot);
PICO_DECLARE_API(pico_get_history_overview);
PICO_DECLARE_API(pico_get_history_dimension_page);
PICO_DECLARE_API(pico_inspect_time_bucket);
PICO_DECLARE_API(pico_validate_custom_range);

/* Entities & Routing Audit (5) */
PICO_DECLARE_API(pico_get_entity_profile);
PICO_DECLARE_API(pico_get_routing_audit);
PICO_DECLARE_API(pico_get_routing_audit_detail);
PICO_DECLARE_API(pico_get_domain_children);
PICO_DECLARE_API(pico_get_app_processes);

/* Storage (3) */
PICO_DECLARE_API(pico_get_storage_stats);
PICO_DECLARE_API(pico_compact_database);
PICO_DECLARE_API(pico_clear_icon_cache);

/* External Controller & Connections (3) */
PICO_DECLARE_API(pico_test_controller_connection);
PICO_DECLARE_API(pico_discover_controllers);
PICO_DECLARE_API(pico_close_connections);

/* System Monitor Panel Controls (3) */
PICO_DECLARE_API(pico_get_system_capabilities);
PICO_DECLARE_API(pico_set_process_monitor);
PICO_DECLARE_API(pico_set_process_query);

/* Logs Pull + ACK (4) */
PICO_DECLARE_API(pico_open_log_view);
PICO_DECLARE_API(pico_detach_log_view);
PICO_DECLARE_API(pico_control_logs);
PICO_DECLARE_API(pico_next_log_batch);

/* Core, TUN, Geo & Ownership (11) */
PICO_DECLARE_API(pico_get_core_status);
PICO_DECLARE_API(pico_manage_tun);
PICO_DECLARE_API(pico_import_core_profile);
PICO_DECLARE_API(pico_activate_profile);
PICO_DECLARE_API(pico_read_active_runtime_yaml);
PICO_DECLARE_API(pico_get_geo_status);
PICO_DECLARE_API(pico_update_geo);
PICO_DECLARE_API(pico_restart_core);
PICO_DECLARE_API(pico_clear_core_owner_conflict);
PICO_DECLARE_API(pico_reclaim_core_owner_conflict);
PICO_DECLARE_API(pico_leave_managed_core);

/* Profiles, Editing, Workspaces & Script Authorization (21) */
PICO_DECLARE_API(pico_list_profiles);
PICO_DECLARE_API(pico_activate_saved_profile);
PICO_DECLARE_API(pico_set_profile_editing);
PICO_DECLARE_API(pico_read_profile_document);
PICO_DECLARE_API(pico_save_profile_draft);
PICO_DECLARE_API(pico_copy_profile_local);
PICO_DECLARE_API(pico_preview_profile_change);
PICO_DECLARE_API(pico_import_remote_profile);
PICO_DECLARE_API(pico_import_local_profile_file);
PICO_DECLARE_API(pico_update_profile);
PICO_DECLARE_API(pico_update_profile_meta);
PICO_DECLARE_API(pico_delete_profile);
PICO_DECLARE_API(pico_preview_runtime_config);
PICO_DECLARE_API(pico_authorize_profile_script);
PICO_DECLARE_API(pico_revoke_profile_script_authorization);
PICO_DECLARE_API(pico_test_profile_script);
PICO_DECLARE_API(pico_read_profile_workspace);
PICO_DECLARE_API(pico_save_profile_workspace_draft);
PICO_DECLARE_API(pico_preview_profile_workspace);
PICO_DECLARE_API(pico_apply_profile_workspace);
PICO_DECLARE_API(pico_test_profile_workspace_script);

/* System Proxy (5) */
PICO_DECLARE_API(pico_get_system_proxy_status);
PICO_DECLARE_API(pico_cancel_system_proxy_pac_confirmation);
PICO_DECLARE_API(pico_set_system_proxy);
PICO_DECLARE_API(pico_restore_system_proxy);
PICO_DECLARE_API(pico_reset_sysproxy_bypass);

/* Settings (2) */
PICO_DECLARE_API(pico_get_settings);
PICO_DECLARE_API(pico_save_settings);

/* Proxies, Switch Check, Delay & Providers (9) */
PICO_DECLARE_API(pico_get_proxies_snapshot);
PICO_DECLARE_API(pico_set_proxy_mode);
PICO_DECLARE_API(pico_select_proxy_node);
PICO_DECLARE_API(pico_inspect_switch_connections);
PICO_DECLARE_API(pico_close_switch_connections);
PICO_DECLARE_API(pico_dismiss_switch_check);
PICO_DECLARE_API(pico_test_proxy_delay);
PICO_DECLARE_API(pico_test_group_delay);
PICO_DECLARE_API(pico_update_proxy_provider);

/* Saved Views & Quick Search (5) */
PICO_DECLARE_API(pico_list_saved_views);
PICO_DECLARE_API(pico_save_saved_view);
PICO_DECLARE_API(pico_delete_saved_view);
PICO_DECLARE_API(pico_resolve_saved_view_chips);
PICO_DECLARE_API(pico_quick_search_entities);

#undef PICO_DECLARE_API

#ifdef __cplusplus
}
#endif

#endif /* PICO_FFI_H */
