import CPicoFFI
import Foundation
import Network
import PicoCoreKit

/// Full M1 closed-loop native end-to-end verifier executed as a sibling of real `pico-mihomo`
/// inside an isolated temporary `Pico.app` bundle copy.
/// Verifies:
///   1. Silent init on isolated PICO_DATA_DIR (simulated sysproxy + simulated TUN + simulated login item)
///   2. Import synthetic DIRECT YAML + explicit activate -> real Mihomo starts on loopback Mixed port
///   3. Real loopback HTTP proxy request through Mihomo -> collector flush -> SQLite byte count > 0
///   4. Window close -> independent menu bar snapshot -> privacy mode toggle -> reopen (logs stay off)
///   5. Simulated sysproxy enable -> injected restore fault -> voluntary UserQuit VETO -> retry restore -> success
///   6. Injected TUN release fault -> voluntary Restart VETO (sysproxyRestored=true, tunReleased=false, no spawn)
///   7. Voluntary UserQuit -> COMMITTED -> destroy -> immediately re-acquire directory lock
///   8. Strictly asserts `pico_real_os_write_count() == 0` throughout.

private let syntheticYAML = """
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

private func fail(_ msg: String) -> Never {
    FileHandle.standardError.write(Data("FAIL [native-e2e]: \(msg)\n".utf8))
    exit(1)
}

private func assertTrue(_ cond: Bool, _ msg: String) {
    if !cond { fail(msg) }
}

private final class LockedBox<T>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: T
    init(_ value: T) { self.value = value }
    func withLock<R>(_ body: (inout T) -> R) -> R {
        lock.lock()
        defer { lock.unlock() }
        return body(&value)
    }
}

/// Minimal loopback HTTP/1.1 server on 127.0.0.1:<ephemeral> that trickles 128 KiB across ~1.6s
/// so Mihomo's 1 Hz `/connections` WebSocket snapshot reliably observes and meters the connection.
private final class LoopbackEchoServer: @unchecked Sendable {
    private let listener: NWListener
    private let queue = DispatchQueue(label: "pico.e2e.echo")
    private let header: Data
    private let chunk: Data
    private let chunkCount: Int = 4
    private(set) var port: UInt16 = 0

    init() throws {
        self.listener = try NWListener(using: .tcp, on: .any)
        self.chunk = Data(repeating: UInt8(ascii: "P"), count: 32_768)
        let totalLen = 32_768 * 4
        let hdr = "HTTP/1.1 200 OK\r\nContent-Length: \(totalLen)\r\nConnection: close\r\n\r\n"
        self.header = Data(hdr.utf8)
    }

    func start() async throws -> UInt16 {
        let resumed = LockedBox(false)
        return try await withCheckedThrowingContinuation { cont in
            listener.stateUpdateHandler = { [weak self, resumed] state in
                switch state {
                case .ready:
                    let first = resumed.withLock { v -> Bool in
                        if v { return false }; v = true; return true
                    }
                    guard first else { return }
                    let p = self?.listener.port?.rawValue ?? 0
                    self?.port = p
                    cont.resume(returning: p)
                case .failed(let err):
                    let first = resumed.withLock { v -> Bool in
                        if v { return false }; v = true; return true
                    }
                    guard first else { return }
                    cont.resume(throwing: err)
                default:
                    break
                }
            }
            listener.newConnectionHandler = { [header, chunk, chunkCount, queue] conn in
                conn.start(queue: queue)
                conn.receive(minimumIncompleteLength: 1, maximumLength: 4096) { _, _, _, _ in
                    conn.send(content: header, completion: .contentProcessed { _ in
                        for idx in 0..<chunkCount {
                            let delay = DispatchTime.now() + .milliseconds(idx * 450)
                            let isLast = (idx == chunkCount - 1)
                            queue.asyncAfter(deadline: delay) {
                                conn.send(content: chunk, completion: .contentProcessed { _ in
                                    if isLast {
                                        conn.cancel()
                                    }
                                })
                            }
                        }
                    })
                }
            }
            listener.start(queue: queue)
        }
    }

    func stop() {
        listener.cancel()
    }
}

/// Sends an HTTP proxy GET request directly to Mihomo's Mixed port `127.0.0.1:<proxyPort>` targeting `127.0.0.1:<targetPort>`.
private func sendTrafficThroughProxy(proxyPort: UInt16, targetPort: UInt16) async throws -> Int {
    let conn = NWConnection(
        host: NWEndpoint.Host("127.0.0.1"),
        port: NWEndpoint.Port(rawValue: proxyPort)!,
        using: .tcp
    )
    let queue = DispatchQueue(label: "pico.e2e.client")
    let stateBox = LockedBox((totalRead: 0, finished: false))
    return try await withCheckedThrowingContinuation { cont in
        let finish: @Sendable (Result<Int, Error>) -> Void = { res in
            let first = stateBox.withLock { st -> Bool in
                if st.finished { return false }
                st.finished = true
                return true
            }
            guard first else { return }
            conn.cancel()
            cont.resume(with: res)
        }

        @Sendable func readMore() {
            conn.receive(minimumIncompleteLength: 1, maximumLength: 65_536) { data, _, isComplete, err in
                let snap = stateBox.withLock { st -> Int in
                    if let data { st.totalRead += data.count }
                    return st.totalRead
                }
                if isComplete {
                    finish(.success(snap))
                    return
                }
                if let err {
                    if snap > 0 { finish(.success(snap)) } else { finish(.failure(err)) }
                    return
                }
                readMore()
            }
        }

        conn.stateUpdateHandler = { state in
            switch state {
            case .ready:
                let req = "GET http://127.0.0.1:\(targetPort)/pico-e2e HTTP/1.1\r\nHost: 127.0.0.1:\(targetPort)\r\nConnection: close\r\n\r\n"
                conn.send(content: Data(req.utf8), completion: .contentProcessed { err in
                    if let err {
                        finish(.failure(err))
                    } else {
                        readMore()
                    }
                })
            case .failed(let err):
                finish(.failure(err))
            default:
                break
            }
        }
        conn.start(queue: queue)
    }
}

@main
struct NativeE2ERunner {
    static func main() async {
        do {
            try await run()
            print("PASS [native-e2e]: complete M1 closed loop verified (REAL_OS_WRITE_COUNT=0)")
            exit(0)
        } catch {
            fail("unhandled error: \(error)")
        }
    }

    @MainActor
    static func run() async throws {
        try PicoCoreClient.verifyABI()
        assertTrue(PicoCoreClient.realOsWriteCount() == 0, "Initial REAL_OS_WRITE_COUNT must be 0")

        let env = ProcessInfo.processInfo.environment
        guard let isoPath = env["PICO_DATA_DIR"], !isoPath.isEmpty else {
            fail("PICO_DATA_DIR must be set for native-e2e")
        }
        let baseTmp = URL(fileURLWithPath: isoPath).deletingLastPathComponent()
        let prodDir = baseTmp.appendingPathComponent("fake-prod-root", isDirectory: true)
        try FileManager.default.createDirectory(at: prodDir, withIntermediateDirectories: true)

        let exeURL = URL(fileURLWithPath: CommandLine.arguments[0])
        let bundleRoot = exeURL.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let geoDir = bundleRoot.appendingPathComponent("Contents/Resources/geo", isDirectory: true)
        let yamlFile = baseTmp.appendingPathComponent("e2e-direct.yaml")
        try syntheticYAML.write(to: yamlFile, atomically: true, encoding: .utf8)

        print("==> [native-e2e] 1. Initializing isolated core in \(isoPath)")
        let model = PicoAppModel()
        let initRes = try await model.client.initialize(
            config: PicoInitConfig(
                productionRoot: prodDir.path,
                overrideDataDir: isoPath,
                bundleGeoDir: geoDir.path,
                isDevHost: true,
                isTest: true
            )
        )
        assertTrue(initRes.capabilities.isolated, "Expected isolated=true")
        assertTrue(initRes.capabilities.simulatedSysproxy, "Expected simulatedSysproxy=true")
        assertTrue(initRes.capabilities.simulatedTun, "Expected simulatedTun=true")
        assertTrue(!initRes.capabilities.allowLoginItem, "Expected allowLoginItem=false")

        model.bootstrap(with: initRes)
        try await model.client.startBackground()

        print("==> [native-e2e] 2. Importing synthetic YAML and explicitly activating real Mihomo")
        let windowCoord = WindowCoordinator(model: model)
        windowCoord.showMainWindow(navigateTo: "overview")

        let imported = try await model.client.importCoreProfile(
            ImportCoreProfileParams(filePath: yamlFile.path, generation: initRes.coreStatus.generation)
        )
        guard let draftId = imported.draft?.id else {
            fail("Imported draft missing id")
        }

        let activated = try await model.client.activateProfile(
            ActivateProfileParams(draft: draftId, generation: imported.generation)
        )
        assertTrue(activated.source == .managed, "Expected source=managed after activate, got \(activated.source)")
        guard let proxyPort = activated.port, proxyPort > 0 else {
            fail("Expected live loopback proxy port after activate")
        }
        let activeYaml = try await model.client.readActiveRuntimeYaml()
        assertTrue(!activeYaml.yaml.isEmpty && activeYaml.port == proxyPort, "ActiveRuntimeYaml must match live Mihomo port")
        print("==> [native-e2e]    Mihomo live on 127.0.0.1:\(proxyPort) (gen=\(activated.generation), rev=\(activeYaml.revision))")

        print("==> [native-e2e] 3. Generating real loopback HTTP traffic through Mihomo & verifying SQLite")
        let server = try LoopbackEchoServer()
        let targetPort = try await server.start()
        defer { server.stop() }

        // Wait briefly for collector WS engine to attach to newly started Mihomo controller
        try await Task.sleep(nanoseconds: 1_200_000_000)

        var totalReceived = 0
        for _ in 0..<2 {
            totalReceived += try await sendTrafficThroughProxy(proxyPort: proxyPort, targetPort: targetPort)
            try await Task.sleep(nanoseconds: 500_000_000)
        }
        assertTrue(totalReceived >= 131_072 * 2, "Expected >=256 KiB relayed through Mihomo, got \(totalReceived)")

        // Wait for at least one collector second tick & query overview snapshot (which flushes to SQLite)
        var recordedBytes: UInt64 = 0
        let deadline = Date().addingTimeInterval(8)
        while Date() < deadline {
            let now = Int64(Date().timeIntervalSince1970)
            let snap = try await model.client.getOverviewSnapshot(
                OverviewSnapshotParams(
                    filter: TrafficFilter(startTs: now - 3600, endTs: now + 60, onlyProxy: false, trafficScope: "all"),
                    domainMode: "root",
                    proxyMode: "exit",
                    automatic: false
                )
            )
            recordedBytes = snap.directDown + snap.directUp + snap.proxyDown + snap.proxyUp
            if recordedBytes > 0 { break }
            try await Task.sleep(nanoseconds: 500_000_000)
        }
        assertTrue(recordedBytes > 0, "Expected recorded traffic bytes > 0 from collector/SQLite, got 0")
        print("==> [native-e2e]    Verified collector + SQLite recorded \(recordedBytes) bytes")

        print("==> [native-e2e] 4. Closing window, checking independent menu snapshot & privacy, reopening")
        let closeStart = Date()
        windowCoord.handleWindowDidClose()
        assertTrue(windowCoord.window == nil, "Window should be nil after close")

        let trayNormal = try await model.client.getTraySnapshot()
        assertTrue(trayNormal.canControl, "Menu bar should remain controllable while window is closed")
        assertTrue(trayNormal.statusText.contains("\(proxyPort)"), "Non-privacy status should show port")

        let cfg = try await model.client.getSettings()
        _ = try await model.client.saveSettings(
            SaveSettingsParams(patch: ["privacyMode": .bool(true)], revision: cfg.revision)
        )
        let trayPriv = try await model.client.getTraySnapshot()
        assertTrue(trayPriv.privacyMode, "Privacy mode must propagate to tray snapshot")
        assertTrue(!trayPriv.statusText.contains("\(proxyPort)"), "Privacy mode must hide loopback port")

        let reopenStart = Date()
        windowCoord.showMainWindow(navigateTo: nil)
        let reopenMs = Date().timeIntervalSince(reopenStart) * 1000.0
        _ = closeStart
        assertTrue(model.activePage == "overview", "Expected allowlisted page control restored")
        print(String(format: "==> [native-e2e]    Window reopen latency (M1 shell): %.1f ms", reopenMs))

        print("==> [native-e2e] 5. Testing real PAC confirmation flow + simulated sysproxy restore fault VETO + retry")
        // 5a. PAC conflict flow via both direct client and PicoAppModel UI path
        try await model.client.injectSimulatedFault(kind: 3)
        await model.refreshAll()
        await model.toggleSystemProxy()
        assertTrue(model.activePage == "repair", "PAC conflict must route UI to repair view, got \(model.activePage)")
        assertTrue(model.bannerError == nil, "PAC conflict should show confirmation banner rather than generic error: \(String(describing: model.bannerError))")
        assertTrue(model.sysProxyStatus?.conflict?.kind == "pac_conflict", "Expected conflict.kind == pac_conflict, got \(String(describing: model.sysProxyStatus?.conflict?.kind))")
        guard let firstToken = model.sysProxyStatus?.conflict?.confirmToken, !firstToken.isEmpty else {
            fail("Expected non-empty PAC confirmToken")
        }
        await model.cancelPacConfirmation()
        assertTrue(model.sysProxyStatus?.conflict == nil, "Expected PAC conflict cleared after cancel")

        // Re-trigger PAC conflict, confirm with token, then restore with default (nil) forceRestoreAmbiguous
        let latestCore = try await model.client.getCoreStatus()
        do {
            _ = try await model.client.setSystemProxy(
                SetSystemProxyParams(generation: latestCore.generation, enabled: true)
            )
            fail("Expected pac_conflict business error when OS PAC is enabled")
        } catch let err as PicoFFIError {
            assertTrue(err == .business(code: "pac_conflict"), "Expected business(pac_conflict), got \(err)")
        }
        let pacStatus = try await model.client.getSystemProxyStatus()
        guard let confirmToken = pacStatus.conflict?.confirmToken, !confirmToken.isEmpty else {
            fail("Expected confirmToken on pac_conflict status")
        }
        let spPacConfirmed = try await model.client.setSystemProxy(
            SetSystemProxyParams(generation: latestCore.generation, enabled: true, confirmToken: confirmToken)
        )
        assertTrue(spPacConfirmed.simulated && spPacConfirmed.state == .active, "Expected active sysproxy after PAC confirm")
        let spPacRestored = try await model.client.restoreSystemProxy()
        assertTrue(spPacRestored.state == .off, "Expected default restoreSystemProxy(nil) to restore cleanly")
        try await model.client.injectSimulatedFault(kind: 4)

        // 5b. Normal simulated sysproxy enable + restore fault VETO + retry
        let spOn = try await model.client.setSystemProxy(
            SetSystemProxyParams(generation: latestCore.generation, enabled: true)
        )
        assertTrue(spOn.simulated && spOn.state == .active, "Expected simulated sysproxy active")

        var replies: [Bool] = []
        var repairOpens = 0
        var spawns = 0
        let term = TerminationCoordinator(
            model: model,
            launchArgs: AppLaunchArguments(
                isScriptWorker: false,
                isSilent: false,
                overrideDataDir: isoPath,
                isDevHost: true
            ),
            onVetoOpenRepair: { repairOpens += 1 },
            onMenuShuttingDownChanged: { _ in },
            replyAppKit: { replies.append($0) },
            spawnReplacement: {
                spawns += 1
                return true
            }
        )

        // Inject simulated sysproxy restore fault (kind=1) -> UserQuit MUST VETO
        try await model.client.injectSimulatedFault(kind: 1)
        let vetoSp = await term.executeShutdownRound(reason: .userQuit, restart: false)
        assertTrue(vetoSp.isVetoed, "Expected UserQuit veto on sysproxy restore failure")
        assertTrue(vetoSp.sysproxyRestored == false, "Expected sysproxyRestored=false")
        assertTrue(repairOpens == 1, "Expected repair view opened on veto")

        // Retry restore with default (nil) forceRestoreAmbiguous -> succeeds cleanly
        let spFixed = try await model.client.restoreSystemProxy()
        assertTrue(spFixed.state == .off, "Expected sysproxy restored to off, got \(spFixed.state)")

        print("==> [native-e2e] 6. Testing TUN release fault VETO on Restart (no replacement spawn)")
        try await model.client.injectSimulatedFault(kind: 2)
        let vetoTun = await term.executeShutdownRound(reason: .restart, restart: true)
        assertTrue(vetoTun.isVetoed, "Expected Restart veto on TUN release failure")
        assertTrue(vetoTun.sysproxyRestored == true && vetoTun.tunReleased == false, "Expected truthful sysproxyRestored=true, tunReleased=false")
        assertTrue(spawns == 0, "Vetoed restart MUST NOT spawn replacement")

        print("==> [native-e2e] 7. Voluntary UserQuit -> COMMITTED -> destroy -> lock re-acquire")
        let reply = term.handleApplicationShouldTerminate()
        assertTrue(reply == .terminateLater, "Expected .terminateLater")
        let termDeadline = Date().addingTimeInterval(15)
        while term.phase != .terminated && Date() < termDeadline {
            try await Task.sleep(nanoseconds: 30_000_000)
        }
        assertTrue(term.phase == .terminated, "Expected phase == .terminated")
        assertTrue(replies == [true], "Expected exactly one AppKit reply(true)")

        let reClient = PicoCoreClient()
        let reInit = try await reClient.initialize(
            config: PicoInitConfig(
                productionRoot: prodDir.path,
                overrideDataDir: isoPath,
                bundleGeoDir: geoDir.path,
                isDevHost: true,
                isTest: true
            )
        )
        assertTrue(
            URL(fileURLWithPath: reInit.dataRoot).resolvingSymlinksInPath().path
                == URL(fileURLWithPath: isoPath).resolvingSymlinksInPath().path,
            "Lock re-acquire failed"
        )
        try await reClient.destroy()

        assertTrue(PicoCoreClient.realOsWriteCount() == 0, "REAL_OS_WRITE_COUNT must stay strictly 0!")
    }
}
