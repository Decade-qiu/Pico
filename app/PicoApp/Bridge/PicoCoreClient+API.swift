import CPicoFFI
import Foundation

// MARK: - Typed Request Payloads

public struct OverviewSnapshotParams: Codable, Sendable {
    public let filter: TrafficFilter
    public let domainMode: String
    public let proxyMode: String
    public let automatic: Bool?

    public init(filter: TrafficFilter, domainMode: String = "root", proxyMode: String = "exit", automatic: Bool? = nil) {
        self.filter = filter
        self.domainMode = domainMode
        self.proxyMode = proxyMode
        self.automatic = automatic
    }
}

public struct ValidateCustomRangeParams: Codable, Sendable {
    public let startDate: String
    public let startTime: String?
    public let startUtcOffsetSec: Int32?
    public let endDate: String
    public let endTime: String?
    public let endUtcOffsetSec: Int32?
    public let anchorTs: Int64?

    public init(
        startDate: String,
        startTime: String? = nil,
        startUtcOffsetSec: Int32? = nil,
        endDate: String,
        endTime: String? = nil,
        endUtcOffsetSec: Int32? = nil,
        anchorTs: Int64? = nil
    ) {
        self.startDate = startDate
        self.startTime = startTime
        self.startUtcOffsetSec = startUtcOffsetSec
        self.endDate = endDate
        self.endTime = endTime
        self.endUtcOffsetSec = endUtcOffsetSec
        self.anchorTs = anchorTs
    }
}

public struct TestControllerParams: Codable, Sendable {
    public let controllerUrl: String
    public let secret: String
    public let discovered: Bool

    public init(controllerUrl: String, secret: String = "", discovered: Bool = false) {
        self.controllerUrl = controllerUrl
        self.secret = secret
        self.discovered = discovered
    }
}

public struct CloseConnectionsParams: Codable, Sendable {
    public let generation: UInt64
    public let ids: [String]?

    public init(generation: UInt64, ids: [String]? = nil) {
        self.generation = generation
        self.ids = ids
    }
}

public struct SetProcessMonitorParams: Codable, Sendable {
    public let subId: UInt64
    public let control: ProcessControl
}

public struct SetProcessQueryParams: Codable, Sendable {
    public let subId: UInt64
    public let query: ProcessQuery
}

public struct ControlLogsParams: Codable, Sendable {
    public let cursor: LogCursor
    public let action: LogAction
}

public struct ManageTunParams: Codable, Sendable {
    public let action: TunAction
    public let generation: UInt64

    public init(action: TunAction, generation: UInt64) {
        self.action = action
        self.generation = generation
    }
}

public struct ImportCoreProfileParams: Codable, Sendable {
    public let url: String?
    public let filePath: String?
    public let generation: UInt64

    public init(url: String? = nil, filePath: String? = nil, generation: UInt64) {
        self.url = url
        self.filePath = filePath
        self.generation = generation
    }
}

public struct ActivateProfileParams: Codable, Sendable {
    public let draft: String
    public let generation: UInt64
    public let port: UInt16?

    public init(draft: String, generation: UInt64, port: UInt16? = nil) {
        self.draft = draft
        self.generation = generation
        self.port = port
    }
}

public struct RestartCoreParams: Codable, Sendable {
    public let generation: UInt64
    public let port: UInt16?

    public init(generation: UInt64, port: UInt16? = nil) {
        self.generation = generation
        self.port = port
    }
}

public struct ActivateSavedProfileParams: Codable, Sendable {
    public let uid: String
    public let generation: UInt64
    public let previewToken: String
    public let revision: String

    public init(uid: String, generation: UInt64, previewToken: String, revision: String) {
        self.uid = uid
        self.generation = generation
        self.previewToken = previewToken
        self.revision = revision
    }
}

public struct LeaveManagedCoreParams: Codable, Sendable {
    public let generation: UInt64
    public let resume: Bool

    public init(generation: UInt64, resume: Bool = true) {
        self.generation = generation
        self.resume = resume
    }
}

public struct SetProfileEditingParams: Codable, Sendable {
    public let uid: String
    public let session: String
    public let editing: Bool

    public init(uid: String, session: String, editing: Bool) {
        self.uid = uid
        self.session = session
        self.editing = editing
    }
}

public struct SetSystemProxyParams: Codable, Sendable {
    public let generation: UInt64
    public let enabled: Bool
    public let confirmToken: String?

    public init(generation: UInt64, enabled: Bool, confirmToken: String? = nil) {
        self.generation = generation
        self.enabled = enabled
        self.confirmToken = confirmToken
    }
}

public struct RestoreSystemProxyParams: Codable, Sendable {
    public let forceRestoreAmbiguous: Bool?

    public init(forceRestoreAmbiguous: Bool? = nil) {
        self.forceRestoreAmbiguous = forceRestoreAmbiguous
    }
}

public struct SaveSettingsParams: Codable, Sendable {
    public let patch: [String: JSONValue]
    public let revision: UInt64
    public let discovered: Bool

    public init(patch: [String: JSONValue], revision: UInt64, discovered: Bool = false) {
        self.patch = patch
        self.revision = revision
        self.discovered = discovered
    }
}

public struct SetProxyModeParams: Codable, Sendable {
    public let mode: String
    public let generation: UInt64

    public init(mode: String, generation: UInt64) {
        self.mode = mode
        self.generation = generation
    }
}

public struct SelectProxyNodeParams: Codable, Sendable {
    public let group: String
    public let node: String
    public let generation: UInt64

    public init(group: String, node: String, generation: UInt64) {
        self.group = group
        self.node = node
        self.generation = generation
    }
}

public struct QuickSearchParams: Codable, Sendable {
    public let query: String
    public let kindFilter: String?
    public let limit: UInt32?

    public init(query: String, kindFilter: String? = nil, limit: UInt32? = 20) {
        self.query = query
        self.kindFilter = kindFilter
        self.limit = limit
    }
}

private struct GenerationPayload: Codable, Sendable { let generation: UInt64 }
private struct RetryPayload: Codable, Sendable { let retry: Bool }
private struct ViewPayload: Codable, Sendable { let view: UInt64 }
private struct UidPayload: Codable, Sendable { let uid: String }
private struct IdPayload: Codable, Sendable { let id: String }
private struct ChipsPayload: Codable, Sendable { let chips: [SavedFilterChip] }

// MARK: - Complete 76-Capability Statically-Bound API + Host Tray Helpers

extension PicoCoreClient {
    // --- Host Tray & Pause Helpers ---

    public func setPaused(_ paused: Bool) async throws -> TraySnapshot {
        let data = try await executeRequest(
            operation: "setPaused",
            payload: Data(),
            policy: .cancellable(seconds: 5),
            cFn: { h, reqId, _, _, cb in
                pico_set_paused(h, reqId, paused, cb)
            }
        )
        return try decodeResponse(TraySnapshot.self, from: data, operation: "setPaused")
    }

    public func getTraySnapshot() async throws -> TraySnapshot {
        let data = try await executeRequest(
            operation: "getTraySnapshot",
            payload: Data(),
            policy: .cancellable(seconds: 5),
            cFn: { h, reqId, _, _, cb in
                pico_get_tray_snapshot(h, reqId, cb)
            }
        )
        return try JSONDecoder().decode(TraySnapshot.self, from: data)
    }

    // --- 1. Statistics & Time Series (5) ---

    public func getOverviewSnapshot(_ params: OverviewSnapshotParams) async throws -> OverviewSnapshot {
        try await invokeJSON(
            operation: "getOverviewSnapshot",
            input: params,
            policy: .cancellable(seconds: 15),
            cFn: pico_get_overview_snapshot
        )
    }

    public func getHistoryOverview(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "getHistoryOverview",
            input: params,
            policy: .cancellable(seconds: 20),
            cFn: pico_get_history_overview
        )
    }

    public func getHistoryOverview(_ request: HistoryOverviewRequest) async throws -> HistoryOverviewSnapshot {
        try await invokeJSON(
            operation: "getHistoryOverview",
            input: request,
            policy: .cancellable(seconds: 20),
            cFn: pico_get_history_overview
        )
    }

    public func getHistoryDimensionPage(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "getHistoryDimensionPage",
            input: params,
            policy: .cancellable(seconds: 20),
            cFn: pico_get_history_dimension_page
        )
    }

    public func getHistoryDimensionPage(_ request: HistoryDimensionPageRequest) async throws -> RankedDimensionPage {
        try await invokeJSON(
            operation: "getHistoryDimensionPage",
            input: request,
            policy: .cancellable(seconds: 20),
            cFn: pico_get_history_dimension_page
        )
    }

    public func inspectTimeBucket(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "inspectTimeBucket",
            input: params,
            policy: .cancellable(seconds: 15),
            cFn: pico_inspect_time_bucket
        )
    }

    public func inspectTimeBucket(_ request: BucketInspectRequest) async throws -> BucketInspectionDto {
        try await invokeJSON(
            operation: "inspectTimeBucket",
            input: request,
            policy: .cancellable(seconds: 15),
            cFn: pico_inspect_time_bucket
        )
    }

    public func validateCustomRange(_ params: ValidateCustomRangeParams) async throws -> LocalTimeValidation {
        try await invokeJSON(
            operation: "validateCustomRange",
            input: params,
            policy: .cancellable(seconds: 5),
            cFn: pico_validate_custom_range
        )
    }

    // --- 2. Entities & Routing Audit (5) ---

    public func getEntityProfile(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "getEntityProfile",
            input: params,
            policy: .cancellable(seconds: 15),
            cFn: pico_get_entity_profile
        )
    }

    public func getEntityProfile(_ request: EntityProfileRequest) async throws -> EntityProfileResponse {
        try await invokeJSON(
            operation: "getEntityProfile",
            input: request,
            policy: .cancellable(seconds: 15),
            cFn: pico_get_entity_profile
        )
    }

    public func getRoutingAudit(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "getRoutingAudit",
            input: params,
            policy: .cancellable(seconds: 20),
            cFn: pico_get_routing_audit
        )
    }

    public func getRoutingAudit(_ request: RoutingAuditRequest) async throws -> RoutingAuditResponse {
        try await invokeJSON(
            operation: "getRoutingAudit",
            input: request,
            policy: .cancellable(seconds: 20),
            cFn: pico_get_routing_audit
        )
    }

    public func getRoutingAuditDetail(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "getRoutingAuditDetail",
            input: params,
            policy: .cancellable(seconds: 15),
            cFn: pico_get_routing_audit_detail
        )
    }

    public func getRoutingAuditDetail(_ params: RoutingAuditDetailParams) async throws -> AuditDetailResponse {
        try await invokeJSON(
            operation: "getRoutingAuditDetail",
            input: params,
            policy: .cancellable(seconds: 15),
            cFn: pico_get_routing_audit_detail
        )
    }

    public func getDomainChildren(_ params: JSONValue) async throws -> [RankItem] {
        try await invokeJSON(
            operation: "getDomainChildren",
            input: params,
            policy: .cancellable(seconds: 15),
            cFn: pico_get_domain_children
        )
    }

    public func getDomainChildren(_ params: DomainChildrenParams) async throws -> [RankItem] {
        try await invokeJSON(
            operation: "getDomainChildren",
            input: params,
            policy: .cancellable(seconds: 15),
            cFn: pico_get_domain_children
        )
    }

    public func getAppProcesses(_ params: JSONValue) async throws -> [RankItem] {
        try await invokeJSON(
            operation: "getAppProcesses",
            input: params,
            policy: .cancellable(seconds: 15),
            cFn: pico_get_app_processes
        )
    }

    public func getAppProcesses(_ params: AppProcessesParams) async throws -> [RankItem] {
        try await invokeJSON(
            operation: "getAppProcesses",
            input: params,
            policy: .cancellable(seconds: 15),
            cFn: pico_get_app_processes
        )
    }

    // --- 3. Storage & Cache (3) ---

    public func getStorageStats() async throws -> StorageStats {
        try await invokeNoInput(
            operation: "getStorageStats",
            policy: .cancellable(seconds: 10),
            cFn: pico_get_storage_stats
        )
    }

    public func compactDatabase() async throws -> StorageStats {
        try await invokeNoInput(
            operation: "compactDatabase",
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_compact_database
        )
    }

    public func clearIconCache() async throws -> StorageStats {
        try await invokeNoInput(
            operation: "clearIconCache",
            policy: .nonInterruptibleWrite(hintSeconds: 3),
            cFn: pico_clear_icon_cache
        )
    }

    // --- 4. Controller & Connections (3) ---

    public func testControllerConnection(_ params: TestControllerParams) async throws -> String {
        try await invokeJSON(
            operation: "testControllerConnection",
            input: params,
            policy: .cancellable(seconds: 10),
            cFn: pico_test_controller_connection
        )
    }

    public func discoverControllers() async throws -> [DiscoveredBackend] {
        try await invokeNoInput(
            operation: "discoverControllers",
            policy: .cancellable(seconds: 10),
            cFn: pico_discover_controllers
        )
    }

    public func closeConnections(_ params: CloseConnectionsParams) async throws -> UInt32 {
        try await invokeJSON(
            operation: "closeConnections",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 3),
            cFn: pico_close_connections
        )
    }

    // --- 5. System Monitor Panel Controls (3) ---

    public func getSystemCapabilities(retry: Bool = false) async throws -> JSONValue {
        try await invokeJSON(
            operation: "getSystemCapabilities",
            input: RetryPayload(retry: retry),
            policy: .cancellable(seconds: 10),
            cFn: pico_get_system_capabilities
        )
    }

    public func setProcessMonitor(subId: UInt64, control: ProcessControl) async throws {
        let _: EmptyResponse = try await invokeJSON(
            operation: "setProcessMonitor",
            input: SetProcessMonitorParams(subId: subId, control: control),
            policy: .cancellable(seconds: 5),
            cFn: pico_set_process_monitor
        )
    }

    public func setProcessQuery(subId: UInt64, query: ProcessQuery) async throws {
        let _: EmptyResponse = try await invokeJSON(
            operation: "setProcessQuery",
            input: SetProcessQueryParams(subId: subId, query: query),
            policy: .cancellable(seconds: 5),
            cFn: pico_set_process_query
        )
    }

    // --- 6. Pull + ACK Logs (4) ---

    public func openLogView() async throws -> LogBatch? {
        try await invokeNoInput(
            operation: "openLogView",
            policy: .cancellable(seconds: 5),
            cFn: pico_open_log_view
        )
    }

    public func detachLogView(view: UInt64) async throws {
        let _: EmptyResponse = try await invokeJSON(
            operation: "detachLogView",
            input: ViewPayload(view: view),
            policy: .cancellable(seconds: 5),
            cFn: pico_detach_log_view
        )
    }

    public func controlLogs(cursor: LogCursor, action: LogAction) async throws -> LogBatch? {
        try await invokeJSON(
            operation: "controlLogs",
            input: ControlLogsParams(cursor: cursor, action: action),
            policy: .cancellable(seconds: 5),
            cFn: pico_control_logs
        )
    }

    public func nextLogBatch(cursor: LogCursor) async throws -> LogBatch? {
        // Long-poll woken by detach/close or incoming log batches (do not aggressively time out)
        try await invokeJSON(
            operation: "nextLogBatch",
            input: cursor,
            policy: .cancellable(seconds: 0),
            cFn: pico_next_log_batch
        )
    }

    // --- 7. Managed Core, TUN & Geo (11) ---

    public func getCoreStatus() async throws -> CoreStatus {
        try await invokeNoInput(
            operation: "getCoreStatus",
            policy: .cancellable(seconds: 5),
            cFn: pico_get_core_status
        )
    }

    public func manageTun(action: TunAction, generation: UInt64) async throws -> CoreStatus {
        try await invokeJSON(
            operation: "manageTun",
            input: ManageTunParams(action: action, generation: generation),
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_manage_tun
        )
    }

    public func importCoreProfile(_ params: ImportCoreProfileParams) async throws -> CoreStatus {
        try await invokeJSON(
            operation: "importCoreProfile",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_import_core_profile
        )
    }

    public func activateProfile(_ params: ActivateProfileParams) async throws -> CoreStatus {
        try await invokeJSON(
            operation: "activateProfile",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 6),
            cFn: pico_activate_profile
        )
    }

    public func readActiveRuntimeYaml() async throws -> ActiveRuntimeYaml {
        try await invokeNoInput(
            operation: "readActiveRuntimeYaml",
            policy: .cancellable(seconds: 5),
            cFn: pico_read_active_runtime_yaml
        )
    }

    public func getGeoStatus() async throws -> JSONValue {
        try await invokeNoInput(
            operation: "getGeoStatus",
            policy: .cancellable(seconds: 10),
            cFn: pico_get_geo_status
        )
    }

    public func updateGeo(generation: UInt64 = 0) async throws -> JSONValue {
        try await invokeJSON(
            operation: "updateGeo",
            input: GenerationPayload(generation: generation),
            policy: .nonInterruptibleWrite(hintSeconds: 10),
            cFn: pico_update_geo
        )
    }

    public func restartCore(generation: UInt64, port: UInt16? = nil) async throws -> CoreStatus {
        try await invokeJSON(
            operation: "restartCore",
            input: RestartCoreParams(generation: generation, port: port),
            policy: .nonInterruptibleWrite(hintSeconds: 6),
            cFn: pico_restart_core
        )
    }

    public func clearCoreOwnerConflict(generation: UInt64) async throws -> CoreStatus {
        try await invokeJSON(
            operation: "clearCoreOwnerConflict",
            input: GenerationPayload(generation: generation),
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_clear_core_owner_conflict
        )
    }

    public func reclaimCoreOwnerConflict(generation: UInt64) async throws -> CoreStatus {
        try await invokeJSON(
            operation: "reclaimCoreOwnerConflict",
            input: GenerationPayload(generation: generation),
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_reclaim_core_owner_conflict
        )
    }

    public func leaveManagedCore(_ params: LeaveManagedCoreParams) async throws -> CoreStatus {
        try await invokeJSON(
            operation: "leaveManagedCore",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_leave_managed_core
        )
    }

    public func leaveManagedCore(generation: UInt64, resume: Bool = true) async throws -> CoreStatus {
        try await leaveManagedCore(LeaveManagedCoreParams(generation: generation, resume: resume))
    }

    // --- 8. Profiles, Workspace, Rules & Scripts (21) ---

    public func listProfiles() async throws -> JSONValue {
        try await invokeNoInput(
            operation: "listProfiles",
            policy: .cancellable(seconds: 10),
            cFn: pico_list_profiles
        )
    }

    public func activateSavedProfile(_ params: ActivateSavedProfileParams) async throws -> CoreStatus {
        try await invokeJSON(
            operation: "activateSavedProfile",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 6),
            cFn: pico_activate_saved_profile
        )
    }

    public func setProfileEditing(_ params: SetProfileEditingParams) async throws {
        let _: EmptyResponse = try await invokeJSON(
            operation: "setProfileEditing",
            input: params,
            policy: .cancellable(seconds: 5),
            cFn: pico_set_profile_editing
        )
    }

    public func readProfileDocument(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "readProfileDocument",
            input: params,
            policy: .cancellable(seconds: 10),
            cFn: pico_read_profile_document
        )
    }

    public func saveProfileDraft(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "saveProfileDraft",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_save_profile_draft
        )
    }

    public func copyProfileLocal(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "copyProfileLocal",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_copy_profile_local
        )
    }

    public func previewProfileChange(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "previewProfileChange",
            input: params,
            policy: .cancellable(seconds: 15),
            cFn: pico_preview_profile_change
        )
    }

    public func importRemoteProfile(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "importRemoteProfile",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 10),
            cFn: pico_import_remote_profile
        )
    }

    public func importLocalProfileFile(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "importLocalProfileFile",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_import_local_profile_file
        )
    }

    public func updateProfile(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "updateProfile",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 10),
            cFn: pico_update_profile
        )
    }

    public func updateProfileMeta(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "updateProfileMeta",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_update_profile_meta
        )
    }

    public func deleteProfile(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "deleteProfile",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_delete_profile
        )
    }

    public func previewRuntimeConfig(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "previewRuntimeConfig",
            input: params,
            policy: .cancellable(seconds: 15),
            cFn: pico_preview_runtime_config
        )
    }

    public func authorizeProfileScript(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "authorizeProfileScript",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_authorize_profile_script
        )
    }

    public func revokeProfileScriptAuthorization(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "revokeProfileScriptAuthorization",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_revoke_profile_script_authorization
        )
    }

    public func testProfileScript(uid: String) async throws -> JSONValue {
        try await invokeJSON(
            operation: "testProfileScript",
            input: UidPayload(uid: uid),
            policy: .cancellable(seconds: 15),
            cFn: pico_test_profile_script
        )
    }

    public func readProfileWorkspace(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "readProfileWorkspace",
            input: params,
            policy: .cancellable(seconds: 10),
            cFn: pico_read_profile_workspace
        )
    }

    public func saveProfileWorkspaceDraft(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "saveProfileWorkspaceDraft",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_save_profile_workspace_draft
        )
    }

    public func previewProfileWorkspace(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "previewProfileWorkspace",
            input: params,
            policy: .cancellable(seconds: 15),
            cFn: pico_preview_profile_workspace
        )
    }

    public func applyProfileWorkspace(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "applyProfileWorkspace",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 8),
            cFn: pico_apply_profile_workspace
        )
    }

    public func testProfileWorkspaceScript(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "testProfileWorkspaceScript",
            input: params,
            policy: .cancellable(seconds: 15),
            cFn: pico_test_profile_workspace_script
        )
    }

    // --- 9. System Proxy (5) ---

    public func getSystemProxyStatus() async throws -> SysProxyStatus {
        try await invokeNoInput(
            operation: "getSystemProxyStatus",
            policy: .cancellable(seconds: 10),
            cFn: pico_get_system_proxy_status
        )
    }

    public func cancelSystemProxyPacConfirmation() async throws -> SysProxyStatus {
        try await invokeNoInput(
            operation: "cancelSystemProxyPacConfirmation",
            policy: .nonInterruptibleWrite(hintSeconds: 3),
            cFn: pico_cancel_system_proxy_pac_confirmation
        )
    }

    public func setSystemProxy(_ params: SetSystemProxyParams) async throws -> SysProxyStatus {
        try await invokeJSON(
            operation: "setSystemProxy",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_set_system_proxy
        )
    }

    public func restoreSystemProxy(_ params: RestoreSystemProxyParams = RestoreSystemProxyParams()) async throws -> SysProxyStatus {
        try await invokeJSON(
            operation: "restoreSystemProxy",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_restore_system_proxy
        )
    }

    public func resetSysproxyBypass(generation: UInt64) async throws -> SysProxyStatus {
        try await invokeJSON(
            operation: "resetSysproxyBypass",
            input: GenerationPayload(generation: generation),
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_reset_sysproxy_bypass
        )
    }

    // --- 10. Settings (2) ---

    public func getSettings() async throws -> AppSettings {
        try await invokeNoInput(
            operation: "getSettings",
            policy: .cancellable(seconds: 5),
            cFn: pico_get_settings
        )
    }

    public func saveSettings(_ params: SaveSettingsParams) async throws -> AppSettings {
        try await invokeJSON(
            operation: "saveSettings",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_save_settings
        )
    }

    // --- 11. Proxies, Switch Check, Delay & Providers (9) ---

    public func getProxiesSnapshot() async throws -> JSONValue {
        try await invokeNoInput(
            operation: "getProxiesSnapshot",
            policy: .cancellable(seconds: 10),
            cFn: pico_get_proxies_snapshot
        )
    }

    public func setProxyMode(_ params: SetProxyModeParams) async throws -> String {
        try await invokeJSON(
            operation: "setProxyMode",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_set_proxy_mode
        )
    }

    public func selectProxyNode(_ params: SelectProxyNodeParams) async throws -> JSONValue {
        try await invokeJSON(
            operation: "selectProxyNode",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_select_proxy_node
        )
    }

    public func inspectSwitchConnections() async throws -> JSONValue {
        try await invokeNoInput(
            operation: "inspectSwitchConnections",
            policy: .cancellable(seconds: 5),
            cFn: pico_inspect_switch_connections
        )
    }

    public func closeSwitchConnections(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "closeSwitchConnections",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_close_switch_connections
        )
    }

    public func dismissSwitchCheck() async throws {
        let _: EmptyResponse = try await invokeNoInput(
            operation: "dismissSwitchCheck",
            policy: .cancellable(seconds: 5),
            cFn: pico_dismiss_switch_check
        )
    }

    public func testProxyDelay(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "testProxyDelay",
            input: params,
            policy: .cancellable(seconds: 20),
            cFn: pico_test_proxy_delay
        )
    }

    public func testGroupDelay(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "testGroupDelay",
            input: params,
            policy: .cancellable(seconds: 25),
            cFn: pico_test_group_delay
        )
    }

    public func updateProxyProvider(_ params: JSONValue) async throws -> JSONValue {
        try await invokeJSON(
            operation: "updateProxyProvider",
            input: params,
            policy: .nonInterruptibleWrite(hintSeconds: 15),
            cFn: pico_update_proxy_provider
        )
    }

    // --- 12. Saved Views & Quick Search (5) ---

    public func listSavedViews() async throws -> [SavedViewDto] {
        try await invokeNoInput(
            operation: "listSavedViews",
            policy: .cancellable(seconds: 10),
            cFn: pico_list_saved_views
        )
    }

    public func saveSavedView(_ view: SavedViewDto) async throws -> SavedViewDto {
        try await invokeJSON(
            operation: "saveSavedView",
            input: view,
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_save_saved_view
        )
    }

    public func deleteSavedView(id: String) async throws -> Bool {
        try await invokeJSON(
            operation: "deleteSavedView",
            input: IdPayload(id: id),
            policy: .nonInterruptibleWrite(hintSeconds: 5),
            cFn: pico_delete_saved_view
        )
    }

    public func resolveSavedViewChips(_ chips: [SavedFilterChip]) async throws -> ResolvedSavedViewChipsDto {
        try await invokeJSON(
            operation: "resolveSavedViewChips",
            input: ChipsPayload(chips: chips),
            policy: .cancellable(seconds: 10),
            cFn: pico_resolve_saved_view_chips
        )
    }

    public func quickSearchEntities(_ params: QuickSearchParams) async throws -> [QuickSearchItemDto] {
        try await invokeJSON(
            operation: "quickSearchEntities",
            input: params,
            policy: .cancellable(seconds: 10),
            cFn: pico_quick_search_entities
        )
    }
}
