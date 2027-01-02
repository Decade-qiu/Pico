import AppKit
import Foundation

/// Single `@MainActor` termination coordinator implementing AppKit `.terminateLater` coalescing,
/// voluntary veto -> repair view, safe restart with isolated-root preservation, and unified
/// SIGTERM / SIGINT handling without spurious AppKit replies.
@MainActor
public final class TerminationCoordinator {
    public enum Phase: Equatable {
        case idle
        case shuttingDown(reason: PicoShutdownReasonSwift)
        case terminated
    }

    public private(set) var phase: Phase = .idle
    private var appKitTerminationPending: Bool = false
    private var restartAfterShutdown: Bool = false
    private var signalSources: [DispatchSourceSignal] = []

    private let model: PicoAppModel
    private let launchArgs: AppLaunchArguments
    private let onVetoOpenRepair: () -> Void
    private let onMenuShuttingDownChanged: (Bool) -> Void
    private let replyAppKit: (Bool) -> Void
    private let spawnReplacement: () -> Bool

    public init(
        model: PicoAppModel,
        launchArgs: AppLaunchArguments,
        onVetoOpenRepair: @escaping () -> Void,
        onMenuShuttingDownChanged: @escaping (Bool) -> Void,
        replyAppKit: @escaping (Bool) -> Void = { shouldTerminate in
            NSApp?.reply(toApplicationShouldTerminate: shouldTerminate)
        },
        spawnReplacement: (() -> Bool)? = nil
    ) {
        self.model = model
        self.launchArgs = launchArgs
        self.onVetoOpenRepair = onVetoOpenRepair
        self.onMenuShuttingDownChanged = onMenuShuttingDownChanged
        self.replyAppKit = replyAppKit
        self.spawnReplacement = spawnReplacement ?? {
            Self.launchReplacementProcess(launchArgs: launchArgs)
        }
    }

    public func installSignalHandlers() {
        guard signalSources.isEmpty else { return }
        for sig in [SIGTERM, SIGINT] {
            signal(sig, SIG_IGN)
            let src = DispatchSource.makeSignalSource(signal: sig, queue: .main)
            src.setEventHandler { [weak self] in
                self?.handleSystemSignal()
            }
            src.resume()
            signalSources.append(src)
        }
    }

    public func removeSignalHandlers() {
        for src in signalSources {
            src.cancel()
        }
        signalSources.removeAll()
    }

    /// AppKit `applicationShouldTerminate(_:)` entrypoint.
    /// Never blocks the main thread; returns `.terminateLater` and coalesces duplicate requests.
    public func handleApplicationShouldTerminate() -> NSApplication.TerminateReply {
        switch phase {
        case .terminated:
            return .terminateNow
        case .shuttingDown:
            appKitTerminationPending = true
            return .terminateLater
        case .idle:
            appKitTerminationPending = true
            startShutdown(reason: .userQuit, restart: false)
            return .terminateLater
        }
    }

    /// Menu / UI voluntary quit.
    public func requestUserQuit() {
        NSApp?.terminate(nil)
    }

    /// Menu / UI voluntary restart Pico (distinct from restarting Mihomo only).
    /// Refuses restart in dev mode if isolated `PICO_DATA_DIR` is missing.
    public func requestRestartApp() -> Bool {
        if launchArgs.isDevHost && (launchArgs.overrideDataDir?.isEmpty ?? true) {
            model.bannerError = BundleIntegrityError.missingDevIsolationDir.localizedMessage(language: model.language)
            return false
        }
        guard phase == .idle else { return false }
        startShutdown(reason: .restart, restart: true)
        return true
    }

    /// Voluntary update pre-check hook (M1 tests trigger & veto; actual updater lands in M5).
    public func requestUpdateShutdown() async -> ShutdownOutcome? {
        guard phase == .idle else { return nil }
        return await executeShutdownRound(reason: .update, restart: false)
    }

    /// Unified SIGTERM / SIGINT path: best-effort non-vetoable shutdown; no spurious AppKit reply if AppKit didn't ask.
    public func handleSystemSignal() {
        switch phase {
        case .terminated:
            exit(0)
        case .shuttingDown:
            // Coalesce onto in-flight shutdown round — never start a second cleanup.
            return
        case .idle:
            startShutdown(reason: .signal, restart: false)
        }
    }

    private func startShutdown(reason: PicoShutdownReasonSwift, restart: Bool) {
        phase = .shuttingDown(reason: reason)
        restartAfterShutdown = restart
        onMenuShuttingDownChanged(true)
        Task { @MainActor [weak self] in
            guard let self else { return }
            _ = await self.executeShutdownRound(reason: reason, restart: restart)
        }
    }

    @discardableResult
    public func executeShutdownRound(
        reason: PicoShutdownReasonSwift,
        restart: Bool
    ) async -> ShutdownOutcome {
        if phase == .idle {
            phase = .shuttingDown(reason: reason)
            restartAfterShutdown = restart
            onMenuShuttingDownChanged(true)
        }

        let outcome: ShutdownOutcome
        do {
            outcome = try await model.client.beginGracefulShutdown(reason: reason)
        } catch {
            if reason == .signal {
                outcome = ShutdownOutcome(
                    outcome: "committed",
                    warnings: ["shutdown_rpc_error"],
                    reason: nil,
                    sysproxyRestored: nil,
                    tunReleased: nil
                )
            } else {
                // Voluntary quit/restart/update must NEVER fabricate a committed outcome on RPC error.
                let veto = ShutdownOutcome(
                    outcome: "vetoed",
                    warnings: nil,
                    reason: "shutdown_rpc_error",
                    sysproxyRestored: false,
                    tunReleased: false
                )
                revertToRepair(reason: veto.reason ?? "shutdown_rpc_error")
                await model.refreshAll()
                return veto
            }
        }

        if outcome.isVetoed {
            // Core restored temporary shutdown flags and kept the instance lock.
            revertToRepair(reason: outcome.reason ?? "restore_failed")
            await model.refreshAll()
            return outcome
        }

        // Committed: stop event stream, destroy Rust core off main thread (releasing directory lock LAST).
        model.stopEventLoop()
        do {
            try await model.client.destroy()
        } catch {
            if reason != .signal {
                // Lock or runtime cleanup did not succeed; refuse to spawn a replacement or confirm quit.
                model.startEventLoop()
                let veto = ShutdownOutcome(
                    outcome: "vetoed",
                    warnings: nil,
                    reason: "destroy_failed",
                    sysproxyRestored: outcome.sysproxyRestored,
                    tunReleased: outcome.tunReleased
                )
                revertToRepair(reason: "destroy_failed")
                await model.refreshAll()
                return veto
            }
        }
        phase = .terminated

        if restartAfterShutdown {
            _ = spawnReplacement()
        }

        if appKitTerminationPending {
            appKitTerminationPending = false
            replyAppKit(true)
        } else if reason == .signal || restartAfterShutdown {
            // Only exit directly if we were NOT driven by AppKit's terminateLater reply (and not in unit tests).
            if NSApp != nil && NSClassFromString("XCTestCase") == nil {
                exit(0)
            }
        }
        return outcome
    }

    private func revertToRepair(reason: String) {
        phase = .idle
        restartAfterShutdown = false
        onMenuShuttingDownChanged(false)
        model.shutdownVetoReason = reason
        if appKitTerminationPending {
            appKitTerminationPending = false
            replyAppKit(false)
        }
        onVetoOpenRepair()
    }

    private static func launchReplacementProcess(launchArgs: AppLaunchArguments) -> Bool {
        guard let exeURL = Bundle.main.executableURL else { return false }
        let process = Process()
        process.executableURL = exeURL
        var args: [String] = []
        if launchArgs.isSilent {
            args.append("--silent")
        }
        process.arguments = args
        var env = ProcessInfo.processInfo.environment
        if let dir = launchArgs.overrideDataDir, !dir.isEmpty {
            env["PICO_DATA_DIR"] = dir
        }
        process.environment = env
        do {
            try process.run()
            return true
        } catch {
            return false
        }
    }
}
