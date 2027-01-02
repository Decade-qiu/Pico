import Foundation
import ServiceManagement

public enum LoginItemAuthState: String, Sendable, Equatable {
    case notRegistered
    case enabled
    case requiresApproval
    case notFound
    case simulatedEnabled
    case simulatedDisabled
}

public struct LoginItemSnapshot: Sendable, Equatable {
    public let desired: Bool
    public let authState: LoginItemAuthState
    public let registered: Bool
    public let simulated: Bool
    public let legacyItemDetected: Bool
    public let error: String?
}

/// Manages `SMAppService.agent(plistName:)` with explicit `--silent` launch argument in production,
/// and strictly switches to an in-memory simulated stand-in whenever `allowLoginItem == false`
/// or before the M5 production cutover gate (`m5RealServiceEnabled`) is opened.
@MainActor
public final class LoginItemController {
    public static let agentPlistName = "com.qzj.pico.launcher.plist"
    /// Defense-in-depth M1 release gate: real `SMAppService` registration stays disabled until M5.
    public static let m5RealServiceEnabled = false

    private let allowRealService: Bool
    private var simulatedRegistered: Bool = false
    private var desired: Bool = false
    private var lastError: String?

    public init(allowRealService: Bool) {
        self.allowRealService = allowRealService && Self.m5RealServiceEnabled
    }

    public func currentSnapshot() -> LoginItemSnapshot {
        guard allowRealService else {
            return LoginItemSnapshot(
                desired: desired,
                authState: simulatedRegistered ? .simulatedEnabled : .simulatedDisabled,
                registered: simulatedRegistered,
                simulated: true,
                legacyItemDetected: false,
                error: lastError
            )
        }
        let service = SMAppService.agent(plistName: Self.agentPlistName)
        let status = service.status
        let auth: LoginItemAuthState
        let reg: Bool
        switch status {
        case .enabled:
            auth = .enabled
            reg = true
        case .requiresApproval:
            auth = .requiresApproval
            reg = false
        case .notFound:
            auth = .notFound
            reg = false
        case .notRegistered:
            auth = .notRegistered
            reg = false
        @unknown default:
            auth = .notRegistered
            reg = false
        }
        // Detect legacy mainApp login item only for this bundle without silent escalation
        let legacyDetected = SMAppService.mainApp.status == .enabled
        return LoginItemSnapshot(
            desired: desired,
            authState: auth,
            registered: reg,
            simulated: false,
            legacyItemDetected: legacyDetected,
            error: lastError
        )
    }

    @discardableResult
    public func applyDesired(_ enable: Bool) -> LoginItemSnapshot {
        desired = enable
        lastError = nil
        guard allowRealService else {
            simulatedRegistered = enable
            return currentSnapshot()
        }
        let service = SMAppService.agent(plistName: Self.agentPlistName)
        do {
            if enable {
                // Never register both mainApp and agent simultaneously
                if SMAppService.mainApp.status == .enabled {
                    try? SMAppService.mainApp.unregister()
                }
                if service.status != .enabled {
                    try service.register()
                }
            } else {
                if service.status == .enabled || service.status == .requiresApproval {
                    try service.unregister()
                }
            }
        } catch {
            lastError = "login_item_failed"
        }
        return currentSnapshot()
    }

    /// Explicit migration helper invoked only by user action when legacy mainApp item is verified.
    @discardableResult
    public func migrateLegacyMainAppItem() -> LoginItemSnapshot {
        guard allowRealService else { return currentSnapshot() }
        if SMAppService.mainApp.status == .enabled {
            try? SMAppService.mainApp.unregister()
        }
        return applyDesired(true)
    }
}
