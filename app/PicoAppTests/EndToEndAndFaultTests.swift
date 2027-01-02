import Foundation
import PicoCoreKit
import XCTest

final class EndToEndAndFaultTests: XCTestCase {
    private static let syntheticDirectYAML = """
    mixed-port: 0
    allow-lan: false
    mode: rule
    log-level: warning
    proxies: []
    proxy-groups:
      - name: PROXY
        type: select
        proxies:
          - DIRECT
    rules:
      - MATCH,DIRECT
    """

    private func makeIsolatedDirs() throws -> (base: URL, prod: URL, iso: URL, geo: URL) {
        let base = FileManager.default.temporaryDirectory
            .appendingPathComponent("pico-e2e-\(UUID().uuidString)", isDirectory: true)
        let prod = base.appendingPathComponent("prod", isDirectory: true)
        let iso = base.appendingPathComponent("iso", isDirectory: true)
        try FileManager.default.createDirectory(at: prod, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: iso, withIntermediateDirectories: true)
        let geo = ABILayoutAndCapabilityTests.repoRoot().appendingPathComponent("core/resources/geo")
        return (base, prod, iso, geo)
    }

    private func locateBuiltAppExecutable() -> URL? {
        if let envBin = ProcessInfo.processInfo.environment["PICO_APP_EXECUTABLE"], !envBin.isEmpty {
            let url = URL(fileURLWithPath: envBin)
            if FileManager.default.isExecutableFile(atPath: url.path) {
                return url
            }
        }
        let root = ABILayoutAndCapabilityTests.repoRoot()
        let arch = ProcessInfo.processInfo.machineHardwareName == "x86_64" ? "x86_64-apple-darwin" : "aarch64-apple-darwin"
        let candidates = [
            root.appendingPathComponent("dist/\(arch)/Pico.app/Contents/MacOS/Pico"),
            root.appendingPathComponent("app/build/\(arch)/Build/Products/Debug/Pico.app/Contents/MacOS/Pico"),
        ]
        return candidates.first { FileManager.default.isExecutableFile(atPath: $0.path) }
    }

    private func runWorkerProcess(
        executable: URL,
        args: [String],
        stdinData: Data,
        timeoutSec: Double = 5.0
    ) throws -> (exitCode: Int32, stdout: Data, stderr: Data) {
        let proc = Process()
        proc.executableURL = executable
        proc.arguments = args
        let inPipe = Pipe()
        let outPipe = Pipe()
        let errPipe = Pipe()
        proc.standardInput = inPipe
        proc.standardOutput = outPipe
        proc.standardError = errPipe
        signal(SIGPIPE, SIG_IGN)
        try proc.run()

        // Write stdin asynchronously on a background queue so an early worker exit
        // (e.g., oversized payload > 10 MiB) never blocks or triggers SIGPIPE.
        let writer = inPipe.fileHandleForWriting
        DispatchQueue.global(qos: .userInitiated).async {
            if !stdinData.isEmpty {
                try? writer.write(contentsOf: stdinData)
            }
            try? writer.close()
        }

        let outData = outPipe.fileHandleForReading.readDataToEndOfFile()
        let errData = errPipe.fileHandleForReading.readDataToEndOfFile()
        let deadline = Date().addingTimeInterval(timeoutSec)
        while proc.isRunning && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.02)
        }
        if proc.isRunning {
            proc.terminate()
            proc.waitUntilExit()
        }
        return (proc.terminationStatus, outData, errData)
    }

    func testRealAppSubprocessScriptWorkerValidInvalidOversizedTimeoutAndSilentPriority() throws {
        guard let exe = locateBuiltAppExecutable() else {
            throw XCTSkip("Pico.app not built yet; build via `make build-app` before running subprocess worker tests")
        }

        // 1. Valid script execution even when `--silent` is ALSO passed (worker takes strict priority!)
        let validReq = """
        {"script":"function main(config, name){ config.mode = 'global'; return config; }","config":{"mode":"rule","proxies":[]},"profileName":"demo"}
        """
        let resValid = try runWorkerProcess(
            executable: exe,
            args: ["--silent", "--pico-script-worker"],
            stdinData: Data(validReq.utf8)
        )
        XCTAssertEqual(resValid.exitCode, 0)
        let parsedValid = try JSONDecoder().decode(JSONValue.self, from: resValid.stdout)
        XCTAssertEqual(parsedValid["ok"]?.boolValue, true)
        XCTAssertEqual(parsedValid["config"]?["mode"]?.stringValue, "global")

        // 2. Invalid JSON input -> structured error reply without crash
        let resBad = try runWorkerProcess(
            executable: exe,
            args: ["--pico-script-worker"],
            stdinData: Data("{not valid json".utf8)
        )
        XCTAssertEqual(resBad.exitCode, 0)
        let parsedBad = try JSONDecoder().decode(JSONValue.self, from: resBad.stdout)
        XCTAssertEqual(parsedBad["ok"]?.boolValue, false)

        // 3. Oversized input (> 10 MiB) -> rejected cleanly with too_large
        let huge = Data(repeating: UInt8(ascii: " "), count: 11 * 1024 * 1024)
        let resHuge = try runWorkerProcess(
            executable: exe,
            args: ["--pico-script-worker"],
            stdinData: huge,
            timeoutSec: 8.0
        )
        XCTAssertEqual(resHuge.exitCode, 0)
        let parsedHuge = try JSONDecoder().decode(JSONValue.self, from: resHuge.stdout)
        XCTAssertEqual(parsedHuge["ok"]?.boolValue, false)
        XCTAssertEqual(parsedHuge["error"]?.stringValue, "too_large")

        // 4. Infinite loop script -> Boa runtime step limit / timeout stops cleanly
        let loopReq = """
        {"script":"function main(config, name){ while(true){} return config; }","config":{"mode":"rule"},"profileName":"demo"}
        """
        let resLoop = try runWorkerProcess(
            executable: exe,
            args: ["--pico-script-worker"],
            stdinData: Data(loopReq.utf8),
            timeoutSec: 6.0
        )
        XCTAssertEqual(resLoop.exitCode, 0)
        let parsedLoop = try JSONDecoder().decode(JSONValue.self, from: resLoop.stdout)
        XCTAssertEqual(parsedLoop["ok"]?.boolValue, false)
    }

    @MainActor
    func testFullM1ClosedLoopFaultInjectionVetoRetryRestartAndLockReacquire() async throws {
        var step = "init-dirs"
        do {
            try await runFullM1ClosedLoop { step = $0 }
        } catch {
            XCTFail("Failed at step '\(step)': \(type(of: error)) -> \(error)")
        }
    }

    @MainActor
    private func runFullM1ClosedLoop(mark: (String) -> Void) async throws {
        let (base, prod, iso, geo) = try makeIsolatedDirs()
        defer { try? FileManager.default.removeItem(at: base) }

        let yamlURL = base.appendingPathComponent("synthetic-direct.yaml")
        try Self.syntheticDirectYAML.write(to: yamlURL, atomically: true, encoding: .utf8)

        mark("initialize")
        let model = PicoAppModel()
        let initRes = try await model.client.initialize(
            config: PicoInitConfig(
                productionRoot: prod.path,
                overrideDataDir: iso.path,
                bundleGeoDir: geo.path,
                isDevHost: true,
                isTest: true
            )
        )
        model.bootstrap(with: initRes)
        mark("startBackground")
        try await model.client.startBackground()

        // 1. Verify directory lock rejects concurrent second instance
        mark("second-init")
        let secondCfg = PicoInitConfig(
            productionRoot: prod.path,
            overrideDataDir: iso.path,
            bundleGeoDir: geo.path,
            isDevHost: true,
            isTest: true
        )
        let secondClient = PicoCoreClient()
        do {
            _ = try await secondClient.initialize(config: secondCfg)
            XCTFail("Expected second instance in same process to be rejected")
        } catch let err as PicoFFIError {
            XCTAssertTrue(err == .alreadyInitialized || err == .instanceBusy)
        }

        // 2. Open window, import synthetic YAML, explicitly activate (if sibling pico-mihomo exists in host bundle)
        mark("showMainWindow-1")
        let windowCoord = WindowCoordinator(model: model)
        windowCoord.showMainWindow(navigateTo: "overview")

        mark("importCoreProfile")
        let imported = try await model.client.importCoreProfile(
            ImportCoreProfileParams(filePath: yamlURL.path, generation: initRes.coreStatus.generation)
        )
        XCTAssertNotNil(imported.draft)

        // Attempt activation when sibling pico-mihomo is present (e.g., inside built Pico.app)
        let hasSiblingCore = FileManager.default.isExecutableFile(
            atPath: AppBootstrap.siblingCoreBinary().path
        )
        if hasSiblingCore, let draftId = imported.draft?.id {
            mark("activateProfile")
            let activated = try await model.client.activateProfile(
                ActivateProfileParams(draft: draftId, generation: imported.generation)
            )
            XCTAssertEqual(activated.source, .managed)
            XCTAssertNotNil(activated.port)
        }

        // 3. PAC confirmation flow: inject simulated PAC -> enable sysproxy -> verify pac_conflict -> cancel
        mark("pac-fault")
        try await model.client.injectSimulatedFault(kind: 3)
        let curStatus = try await model.client.getCoreStatus()
        if curStatus.port != nil {
            do {
                _ = try await model.client.setSystemProxy(
                    SetSystemProxyParams(generation: curStatus.generation, enabled: true)
                )
                XCTFail("Expected pac_conflict error when OS PAC is active")
            } catch let err as PicoFFIError {
                XCTAssertEqual(err, .business(code: "pac_conflict"))
            }
            let spStatus = try await model.client.getSystemProxyStatus()
            XCTAssertEqual(spStatus.conflict?.kind, "pac_conflict")
            XCTAssertNotNil(spStatus.conflict?.confirmToken)
            let spCancelled = try await model.client.cancelSystemProxyPacConfirmation()
            XCTAssertNil(spCancelled.conflict)
        }
        try await model.client.injectSimulatedFault(kind: 4)

        // 4. Close window -> menu bar snapshot remains independently queryable (with privacy toggle)
        mark("close-and-tray")
        windowCoord.handleWindowDidClose()
        let trayOff = try await model.client.getTraySnapshot()
        XCTAssertFalse(trayOff.privacyMode)

        mark("save-privacy")
        let cfgNow = try await model.client.getSettings()
        _ = try await model.client.saveSettings(
            SaveSettingsParams(patch: ["privacyMode": .bool(true)], revision: cfgNow.revision)
        )
        let trayPriv = try await model.client.getTraySnapshot()
        XCTAssertTrue(trayPriv.privacyMode)

        // 5. Reopen window -> controls preserved
        mark("reopen-window")
        windowCoord.showMainWindow(navigateTo: nil)
        XCTAssertEqual(model.activePage, "overview")

        // 6. Voluntary shutdown + Restart VETO test via TerminationCoordinator (TUN release fault kind=2)
        mark("veto-restart")
        var appKitReplies: [Bool] = []
        var repairOpenedCount = 0
        var replacementSpawnedCount = 0
        let term = TerminationCoordinator(
            model: model,
            launchArgs: AppLaunchArguments(
                isScriptWorker: false,
                isSilent: false,
                overrideDataDir: iso.path,
                isDevHost: true
            ),
            onVetoOpenRepair: { repairOpenedCount += 1 },
            onMenuShuttingDownChanged: { _ in },
            replyAppKit: { shouldTerminate in appKitReplies.append(shouldTerminate) },
            spawnReplacement: {
                replacementSpawnedCount += 1
                return true
            }
        )

        try await model.client.injectSimulatedFault(kind: 2)
        let restartOutcome = await term.executeShutdownRound(reason: .restart, restart: true)
        XCTAssertTrue(restartOutcome.isVetoed, "Restart must veto when TUN release fails")
        XCTAssertEqual(restartOutcome.sysproxyRestored, true)
        XCTAssertEqual(restartOutcome.tunReleased, false)
        XCTAssertEqual(replacementSpawnedCount, 0, "Vetoed restart must NEVER spawn a replacement process")
        XCTAssertEqual(repairOpenedCount, 1)
        XCTAssertEqual(term.phase, .idle)

        mark("veto-update")
        try await model.client.injectSimulatedFault(kind: 2)
        let updateOutcome = await term.requestUpdateShutdown()
        XCTAssertEqual(updateOutcome?.isVetoed, true)
        XCTAssertEqual(repairOpenedCount, 2)

        mark("terminateLater-commit")
        let reply = term.handleApplicationShouldTerminate()
        XCTAssertEqual(reply, .terminateLater)
        let deadline = Date().addingTimeInterval(10)
        while term.phase != .terminated && Date() < deadline {
            try? await Task.sleep(nanoseconds: 25_000_000)
        }
        windowCoord.handleWindowDidClose()
        XCTAssertEqual(term.phase, .terminated)
        XCTAssertEqual(appKitReplies, [true])

        mark("reacquire-lock")
        let reClient = PicoCoreClient()
        let reInit = try await reClient.initialize(
            config: PicoInitConfig(
                productionRoot: prod.path,
                overrideDataDir: iso.path,
                bundleGeoDir: geo.path,
                isDevHost: true,
                isTest: true
            )
        )
        XCTAssertEqual(
            URL(fileURLWithPath: reInit.dataRoot).resolvingSymlinksInPath().path,
            iso.resolvingSymlinksInPath().path
        )
        try await reClient.destroy()

        XCTAssertEqual(PicoCoreClient.realOsWriteCount(), 0)
    }
}

private extension ProcessInfo {
    var machineHardwareName: String {
        var sysinfo = utsname()
        uname(&sysinfo)
        return withUnsafePointer(to: &sysinfo.machine) {
            $0.withMemoryRebound(to: CChar.self, capacity: 1) {
                String(cString: $0)
            }
        }
    }
}
