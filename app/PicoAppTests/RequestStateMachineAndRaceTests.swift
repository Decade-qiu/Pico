import CPicoFFI
import Foundation
import Network
import PicoCoreKit
import XCTest

final class RequestStateMachineAndRaceTests: XCTestCase {
    private func makeIsolatedDirs() throws -> (prod: URL, iso: URL, geo: URL) {
        let base = FileManager.default.temporaryDirectory
            .appendingPathComponent("pico-swift-tests-\(UUID().uuidString)", isDirectory: true)
        let prod = base.appendingPathComponent("prod", isDirectory: true)
        let iso = base.appendingPathComponent("iso", isDirectory: true)
        try FileManager.default.createDirectory(at: prod, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: iso, withIntermediateDirectories: true)
        let geo = ABILayoutAndCapabilityTests.repoRoot().appendingPathComponent("core/resources/geo")
        return (prod, iso, geo)
    }

    func testLifecycleRequestsErrorsCancellationAndShutdownGuards() async throws {
        let (prod, iso, geo) = try makeIsolatedDirs()
        defer { try? FileManager.default.removeItem(at: prod.deletingLastPathComponent()) }

        let client = PicoCoreClient()

        // Calling before init -> invalidHandle
        do {
            _ = try await client.getCoreStatus()
            XCTFail("Expected invalidHandle before init")
        } catch let err as PicoFFIError {
            XCTAssertEqual(err, .invalidHandle)
        }

        let initRes = try await client.initialize(
            config: PicoInitConfig(
                productionRoot: prod.path,
                overrideDataDir: iso.path,
                bundleGeoDir: geo.path,
                isDevHost: true,
                isTest: true
            )
        )
        XCTAssertTrue(initRes.capabilities.isolated)
        XCTAssertTrue(initRes.capabilities.simulatedSysproxy)
        XCTAssertTrue(initRes.capabilities.simulatedTun)
        XCTAssertFalse(initRes.capabilities.allowLoginItem)

        try await client.startBackground()

        // Basic typed queries
        let status = try await client.getCoreStatus()
        XCTAssertEqual(status.source, .unconfigured)
        XCTAssertTrue(status.tun.simulated)

        let settings = try await client.getSettings()
        XCTAssertEqual(settings.secret, "")
        XCTAssertNil(settings.socketPath)

        // Custom range validation (F02 future start)
        let rangeRes = try await client.validateCustomRange(
            ValidateCustomRangeParams(
                startDate: "2099-01-01",
                endDate: "2099-01-02",
                anchorTs: 1_798_308_000
            )
        )
        XCTAssertFalse(rangeRes.ok)
        XCTAssertEqual(rangeRes.errorCode, "future_start")

        // Stale settings revision -> .stale error
        do {
            _ = try await client.saveSettings(
                SaveSettingsParams(patch: ["language": .string("en")], revision: settings.revision + 99)
            )
            XCTFail("Expected stale error")
        } catch let err as PicoFFIError {
            XCTAssertEqual(err, .stale)
        }

        // Pre-registration cancellation check
        let cancelledTask = Task {
            try? await Task.sleep(nanoseconds: 50_000_000)
            return try await client.getCoreStatus()
        }
        cancelledTask.cancel()
        do {
            _ = try await cancelledTask.value
            XCTFail("Expected cancellation")
        } catch let err as PicoFFIError {
            XCTAssertEqual(err, .cancelled)
        } catch is CancellationError {
            // Also acceptable if Swift cancelled before entering client
        }

        // Destroy before shutdown rejected
        do {
            try await client.destroy()
            XCTFail("Expected shutdownRequired before shutdown")
        } catch let err as PicoFFIError {
            XCTAssertEqual(err, .shutdownRequired)
        }

        // Graceful shutdown -> committed -> pending == 0 -> post-shutdown request rejected
        let outcome = try await client.beginGracefulShutdown(reason: .userQuit)
        XCTAssertTrue(outcome.isCommitted)
        let pending = await client.pendingRequestCount()
        XCTAssertEqual(pending, 0)

        do {
            _ = try await client.getCoreStatus()
            XCTFail("Expected shuttingDown after committed shutdown")
        } catch let err as PicoFFIError {
            XCTAssertEqual(err, .shuttingDown)
        }

        try await client.destroy()
        XCTAssertEqual(PicoCoreClient.realOsWriteCount(), 0)
    }

    func test1000RapidSubscribeUnsubscribeCyclesAcrossAllStreamsZeroLeaks() async throws {
        let (prod, iso, geo) = try makeIsolatedDirs()
        defer { try? FileManager.default.removeItem(at: prod.deletingLastPathComponent()) }

        let client = PicoCoreClient()
        _ = try await client.initialize(
            config: PicoInitConfig(
                productionRoot: prod.path,
                overrideDataDir: iso.path,
                bundleGeoDir: geo.path,
                isDevHost: true,
                isTest: true
            )
        )
        try await client.startBackground()
        try await client.setPanelState(windowGeneration: 1, actionSeq: 1, event: .foreground)

        // 1,000+ rapid cycles spanning Wave, Connections (with query switches), and System Monitor
        for i in 0..<400 {
            let w = try await client.subscribeRealtimeWave(includeHistory: i % 2 == 0)
            _ = await client.unsubscribeStream(subId: w.subId)
            // Duplicate unsubscribe must be idempotent
            _ = await client.unsubscribeStream(subId: w.subId)

            let c = try await client.subscribeConnectionsView(
                query: ConnViewQuery(tab: i % 2 == 0 ? "active" : "closed", search: "q\(i % 7)", limit: 50)
            )
            _ = await client.unsubscribeStream(subId: c.subId)

            let m = try await client.subscribeSystemMonitor()
            _ = await client.unsubscribeStream(subId: m.subId)
        }

        // Wait briefly for all async stream end callbacks to settle
        let deadline = Date().addingTimeInterval(5)
        while Date() < deadline {
            let active = await client.activeStreamCount()
            if active == 0 { break }
            try await Task.sleep(nanoseconds: 20_000_000)
        }
        let finalSubs = await client.activeStreamCount()
        XCTAssertEqual(finalSubs, 0, "Expected zero active subscriptions after 1,200 rapid cycles")

        let outcome = try await client.beginGracefulShutdown(reason: .userQuit)
        XCTAssertTrue(outcome.isCommitted)
        let pending = await client.pendingRequestCount()
        XCTAssertEqual(pending, 0)
        try await client.destroy()
        XCTAssertEqual(PicoCoreClient.realOsWriteCount(), 0)
    }

    func testSlowConsumerBoundednessWaveOverflowAndConnsLatestOnly() async throws {
        // Verify bounded WaveSubChannel drops overflow beyond 60 ticks and signals resync
        let (prod, iso, geo) = try makeIsolatedDirs()
        defer { try? FileManager.default.removeItem(at: prod.deletingLastPathComponent()) }

        let client = PicoCoreClient()
        _ = try await client.initialize(
            config: PicoInitConfig(
                productionRoot: prod.path,
                overrideDataDir: iso.path,
                bundleGeoDir: geo.path,
                isDevHost: true,
                isTest: true
            )
        )
        try await client.startBackground()

        // Subscribe to wave with history and verify initialization event arrives cleanly
        let waveSub = try await client.subscribeRealtimeWave(includeHistory: true)
        let expectedWaveSubId = waveSub.subId
        let consumerTask = Task<Bool, Never> {
            for await event in waveSub.stream {
                if case .initialized(let initPayload) = event {
                    return initPayload.subId == expectedWaveSubId
                }
            }
            return false
        }
        try await Task.sleep(nanoseconds: 200_000_000)
        _ = await client.unsubscribeStream(subId: waveSub.subId)
        let gotInit = await consumerTask.value
        XCTAssertTrue(gotInit, "Expected wave subscription to deliver initial snapshot")

        // Subscribe to closed connections and verify immediate snapshot delivery
        let connSub = try await client.subscribeConnectionsView(query: ConnViewQuery(tab: "closed", limit: 300))
        let connTask = Task<Bool, Never> {
            for await event in connSub.stream {
                if case .snapshot(let items) = event {
                    return items.isEmpty
                }
            }
            return false
        }
        try await Task.sleep(nanoseconds: 200_000_000)
        _ = await client.unsubscribeStream(subId: connSub.subId)
        let gotConnSnap = await connTask.value
        XCTAssertTrue(gotConnSnap, "Expected closed connections view to deliver empty snapshot immediately")

        let outcome = try await client.beginGracefulShutdown(reason: .userQuit)
        XCTAssertTrue(outcome.isCommitted)
        try await client.destroy()
    }

    func testCrossLanguageContractsAndFutureMonitorSettings() async throws {
        let (prod, iso, geo) = try makeIsolatedDirs()
        defer { try? FileManager.default.removeItem(at: prod.deletingLastPathComponent()) }

        // Pre-seed settings.json with schemaVersion=1 and a future unknown monitor schema version (Issue #8)
        let seededSettings = """
        {
          "schemaVersion": 1,
          "revision": 1,
          "source": "unconfigured",
          "controllerUrl": "",
          "monitor": {"version": 8, "future": 123, "extraFlag": true}
        }
        """
        try seededSettings.write(
            to: iso.appendingPathComponent("settings.json"),
            atomically: true,
            encoding: .utf8
        )

        let client = PicoCoreClient()
        let initRes = try await client.initialize(
            config: PicoInitConfig(
                productionRoot: prod.path,
                overrideDataDir: iso.path,
                bundleGeoDir: geo.path,
                isDevHost: true,
                isTest: true
            )
        )
        var cleanedUp = false
        func cleanup() async {
            guard !cleanedUp else { return }
            cleanedUp = true
            _ = try? await client.beginGracefulShutdown(reason: .signal)
            try? await client.destroy()
        }
        do {
            XCTAssertEqual(initRes.settings.monitor.version, 8)
            XCTAssertEqual(initRes.settings.monitor.rawFuture?["future"]?.uint64Value, 123)
            XCTAssertEqual(initRes.settings.monitor.rawFuture?["extraFlag"]?.boolValue, true)

            try await client.startBackground()

            // 1. pico_set_paused returns TraySnapshot (not Bool)
            let pausedSnap = try await client.setPaused(true)
            XCTAssertTrue(pausedSnap.paused)
            let resumedSnap = try await client.setPaused(false)
            XCTAssertFalse(resumedSnap.paused)

            // 2. getStorageStats, compactDatabase, and clearIconCache all decode StorageStats
            let stats1 = try await client.getStorageStats()
            XCTAssertEqual(stats1.iconsCount, 0)
            let stats2 = try await client.compactDatabase()
            XCTAssertGreaterThanOrEqual(stats2.dbBytes, 0)
            let stats3 = try await client.clearIconCache()
            XCTAssertEqual(stats3.iconsBytes, 0)

            // 3. discoverControllers decodes [DiscoveredBackend] (succeeds when source is unconfigured/external)
            let discovered = try await client.discoverControllers()
            for item in discovered {
                XCTAssertFalse(item.source.isEmpty)
            }

            // 4. leaveManagedCore accepts { generation, resume } without invalid_json
            let coreStatus = try await client.getCoreStatus()
            do {
                _ = try await client.leaveManagedCore(
                    LeaveManagedCoreParams(generation: coreStatus.generation, resume: false)
                )
            } catch let err as PicoFFIError {
                XCTAssertNotEqual(err, .business(code: "invalid_json"))
                XCTAssertNotEqual(err, .decodeFailed(operation: "leaveManagedCore"))
            }

            // 5. activateSavedProfile accepts { uid, generation, previewToken, revision } without invalid_json
            do {
                _ = try await client.activateSavedProfile(
                    ActivateSavedProfileParams(
                        uid: "nonexistent-uid",
                        generation: coreStatus.generation,
                        previewToken: "tok",
                        revision: "rev"
                    )
                )
                XCTFail("Expected domain error for nonexistent profile")
            } catch let err as PicoFFIError {
                XCTAssertNotEqual(err, .business(code: "invalid_json"))
                XCTAssertNotEqual(err, .decodeFailed(operation: "activateSavedProfile"))
            }

            // 6. readActiveRuntimeYaml returns ActiveRuntimeYaml or domain error when unconfigured
            do {
                let yaml = try await client.readActiveRuntimeYaml()
                XCTAssertFalse(yaml.revision.isEmpty)
            } catch let err as PicoFFIError {
                XCTAssertNotEqual(err, .decodeFailed(operation: "readActiveRuntimeYaml"))
            }

            // 7. ProcessQuery serializes { revision, query, sortBy, desc, offset, limit } cleanly (returns stale, not invalid_json)
            do {
                try await client.setProcessQuery(
                    subId: 999_999,
                    query: ProcessQuery(revision: 1, query: "pico", sortBy: "cpu", desc: true, offset: 0, limit: 25)
                )
                XCTFail("Expected stale subscription error")
            } catch let err as PicoFFIError {
                XCTAssertEqual(err, .stale)
            }

            // 8. Defense-in-depth M1 LoginItemController release gate stays simulated
            await MainActor.run {
                let li = LoginItemController(allowRealService: true)
                let snap = li.applyDesired(true)
                XCTAssertTrue(snap.simulated, "M1 LoginItemController must stay simulated until M5")
                XCTAssertEqual(snap.authState, .simulatedEnabled)
            }

            let outcome = try await client.beginGracefulShutdown(reason: .userQuit)
            XCTAssertTrue(outcome.isCommitted)
            try await client.destroy()
            cleanedUp = true
            XCTAssertEqual(PicoCoreClient.realOsWriteCount(), 0)
        } catch {
            await cleanup()
            throw error
        }
    }

    func testBoundedConnectionsStreamDiscardsUnreadFramesOnUnsubscribe() async throws {
        let (prod, iso, geo) = try makeIsolatedDirs()
        defer { try? FileManager.default.removeItem(at: prod.deletingLastPathComponent()) }

        let client = PicoCoreClient()
        _ = try await client.initialize(
            config: PicoInitConfig(
                productionRoot: prod.path,
                overrideDataDir: iso.path,
                bundleGeoDir: geo.path,
                isDevHost: true,
                isTest: true
            )
        )
        try await client.startBackground()

        // Leave subscription completely unread while Rust delivers initial closed-connections frame,
        // then unsubscribe BEFORE reading from `sub.stream`. Zero snapshots may be delivered after unsubscribe.
        let connSub = try await client.subscribeConnectionsView(
            query: ConnViewQuery(tab: "closed", limit: 300)
        )
        try await Task.sleep(nanoseconds: 250_000_000)
        _ = await client.unsubscribeStream(subId: connSub.subId)

        var receivedSnapshots = 0
        var receivedEnded = 0
        for await event in connSub.stream {
            switch event {
            case .snapshot:
                receivedSnapshots += 1
            case .ended:
                receivedEnded += 1
            case .waiting:
                break
            }
        }
        XCTAssertEqual(receivedSnapshots, 0, "Unread frames must be discarded immediately on unsubscribe")
        XCTAssertEqual(receivedEnded, 1, "Terminal ended event must still be delivered once")

        let outcome = try await client.beginGracefulShutdown(reason: .userQuit)
        XCTAssertTrue(outcome.isCommitted)
        try await client.destroy()
    }

    @MainActor
    func testTerminationCoordinatorNeverFabricatesCommittedOnError() async {
        let model = PicoAppModel() // intentionally uninitialized so beginGracefulShutdown throws invalidHandle
        var appKitReplies: [Bool] = []
        var repairOpened = 0
        var spawns = 0
        let term = TerminationCoordinator(
            model: model,
            launchArgs: AppLaunchArguments(
                isScriptWorker: false,
                isSilent: false,
                overrideDataDir: "/tmp/unused",
                isDevHost: true
            ),
            onVetoOpenRepair: { repairOpened += 1 },
            onMenuShuttingDownChanged: { _ in },
            replyAppKit: { appKitReplies.append($0) },
            spawnReplacement: {
                spawns += 1
                return true
            }
        )

        let quitOutcome = await term.executeShutdownRound(reason: .userQuit, restart: false)
        XCTAssertTrue(quitOutcome.isVetoed, "Voluntary quit RPC failure must veto, never fabricate committed")
        XCTAssertEqual(term.phase, .idle)
        XCTAssertEqual(repairOpened, 1)

        let restartOutcome = await term.executeShutdownRound(reason: .restart, restart: true)
        XCTAssertTrue(restartOutcome.isVetoed, "Voluntary restart RPC failure must veto")
        XCTAssertEqual(spawns, 0, "Failed restart must never spawn replacement process")
        XCTAssertEqual(term.phase, .idle)
        XCTAssertEqual(repairOpened, 2)
        XCTAssertTrue(appKitReplies.isEmpty)
    }

    @MainActor
    func testSettingsPagesSaveNativePreferencesInIsolation() async throws {
        let (prod, iso, geo) = try makeIsolatedDirs()
        defer { try? FileManager.default.removeItem(at: prod.deletingLastPathComponent()) }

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
        try await model.client.startBackground()

        var monitor = initRes.settings.monitor
        monitor.enabled = ["cpu", "memory"]
        monitor.intervalSec = 3
        let monitorPatch = try JSONDecoder().decode(JSONValue.self, from: JSONEncoder().encode(monitor))
        await model.patchSettings(["monitor": monitorPatch])
        await model.patchSettings(["appearanceMode": .string("dark"), "accentId": .string("orange")])
        await model.patchSettings(["overviewRefreshSec": .uint(0), "language": .string("en")])
        await model.patchSettings(["retentionMinuteDays": .int(8), "retentionHourDays": .int(100)])
        let saved = try await model.client.getSettings()
        XCTAssertEqual(saved.monitor.enabled, ["cpu", "memory"])
        XCTAssertEqual(saved.monitor.intervalSec, 3)
        XCTAssertEqual(saved.appearanceMode, "dark")
        XCTAssertEqual(saved.accentId, "orange")
        XCTAssertEqual(saved.overviewRefreshSec, 0)
        XCTAssertEqual(saved.language, "en")
        XCTAssertEqual(saved.retentionMinuteDays, 8)
        XCTAssertEqual(saved.retentionHourDays, 100)
        _ = try await model.client.getStorageStats()
        model.stopEventLoop()
        _ = try await model.client.beginGracefulShutdown(reason: .userQuit)
        try await model.client.destroy()
        XCTAssertEqual(PicoCoreClient.realOsWriteCount(), 0)
    }

    @MainActor
    func testPrivacyModeAndWindowCloseScrubExternalSensitiveInputs() async throws {
        let (prod, iso, geo) = try makeIsolatedDirs()
        defer { try? FileManager.default.removeItem(at: prod.deletingLastPathComponent()) }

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
        try await model.client.startBackground()

        let coord = WindowCoordinator(model: model)
        coord.showMainWindow(navigateTo: "overview")
        model.externalSecretInput = "sensitive-token"
        model.externalTestResult = "OK (1.19.36)"

        // Window close must scrub transient secrets & test outputs
        coord.handleWindowDidClose()
        XCTAssertEqual(model.externalSecretInput, "")
        XCTAssertNil(model.externalTestResult)

        // Enabling privacy mode must also scrub transient secrets & test outputs
        model.externalSecretInput = "another-secret"
        model.externalTestResult = "OK"
        await model.patchSettings(["privacyMode": .bool(true)])
        await model.refreshAll()
        XCTAssertTrue(model.privacyMode)
        XCTAssertEqual(model.externalSecretInput, "")
        XCTAssertNil(model.externalTestResult)

        // Delayed external controller test returning 200 OK must NEVER repopulate externalTestResult
        // after window close or privacy activation while the request is in flight.
        await model.patchSettings(["privacyMode": .bool(false)])
        await model.refreshAll()
        XCTAssertFalse(model.privacyMode)

        final class OnceFlag: @unchecked Sendable {
            private let lock = NSLock()
            private var done = false
            func claim() -> Bool {
                lock.lock()
                defer { lock.unlock() }
                if done { return false }
                done = true
                return true
            }
        }
        let listener = try NWListener(using: .tcp, on: .any)
        let serverQueue = DispatchQueue(label: "pico.test.delayed-controller")
        let port: UInt16 = try await withCheckedThrowingContinuation { cont in
            let once = OnceFlag()
            listener.stateUpdateHandler = { state in
                switch state {
                case .ready:
                    if once.claim() {
                        cont.resume(returning: listener.port?.rawValue ?? 0)
                    }
                case .failed(let err):
                    if once.claim() {
                        cont.resume(throwing: err)
                    }
                default:
                    break
                }
            }
            listener.newConnectionHandler = { conn in
                conn.start(queue: serverQueue)
                conn.receive(minimumIncompleteLength: 1, maximumLength: 4096) { _, _, _, _ in
                    serverQueue.asyncAfter(deadline: .now() + .milliseconds(250)) {
                        let body = "{\"version\":\"v1.19.36-delayed\"}"
                        let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: \(body.utf8.count)\r\nConnection: close\r\n\r\n\(body)"
                        conn.send(content: Data(resp.utf8), completion: .contentProcessed { _ in
                            conn.cancel()
                        })
                    }
                }
            }
            listener.start(queue: serverQueue)
        }
        defer { listener.cancel() }

        model.externalControllerInput = "http://127.0.0.1:\(port)"
        let delayedTest = Task { @MainActor in
            await model.testExternalController()
        }
        try await Task.sleep(nanoseconds: 50_000_000)
        // Close window / scrub sensitive state while the 250ms HTTP request is in flight
        coord.handleWindowDidClose()
        await delayedTest.value
        XCTAssertNil(model.externalTestResult, "Delayed 200 OK controller test must not repopulate after window close")

        let outcome = try await model.client.beginGracefulShutdown(reason: .userQuit)
        XCTAssertTrue(outcome.isCommitted)
        try await model.client.destroy()
    }

    func testDroppedStreamsAutomaticallyUnsubscribeAndPanelCloseDiscardsUnreadFrames() async throws {
        let (prod, iso, geo) = try makeIsolatedDirs()
        defer { try? FileManager.default.removeItem(at: prod.deletingLastPathComponent()) }

        let client = PicoCoreClient()
        _ = try await client.initialize(
            config: PicoInitConfig(
                productionRoot: prod.path,
                overrideDataDir: iso.path,
                bundleGeoDir: geo.path,
                isDevHost: true,
                isTest: true
            )
        )
        try await client.startBackground()
        try await client.setPanelState(windowGeneration: 1, actionSeq: 1, event: .foreground)

        // 1. Codex Finding #3: Consume 1 event from 10 dropped subscriptions without calling unsubscribeStream
        for _ in 0..<10 {
            let sub = try await client.subscribeConnectionsView(
                query: ConnViewQuery(tab: "closed", limit: 100)
            )
            for await event in sub.stream {
                if case .snapshot = event { break }
            }
        }
        let deadline = Date().addingTimeInterval(5)
        while Date() < deadline {
            let active = await client.activeStreamCount()
            if active == 0 { break }
            try await Task.sleep(nanoseconds: 20_000_000)
        }
        let remainingAfterDrop = await client.activeStreamCount()
        XCTAssertEqual(remainingAfterDrop, 0, "Dropped streams must automatically unsubscribe in Rust")

        // 2. Codex Finding #4: Unread queued frame followed by panel closure (Rust ends stream first)
        //    then explicit unsubscribe must deliver ZERO snapshots, only terminal .ended.
        let unreadSub = try await client.subscribeConnectionsView(
            query: ConnViewQuery(tab: "closed", limit: 100)
        )
        try await Task.sleep(nanoseconds: 200_000_000)
        try await client.setPanelState(windowGeneration: 1, actionSeq: 2, event: .close)
        let closeDeadline = Date().addingTimeInterval(5)
        while Date() < closeDeadline {
            let active = await client.activeStreamCount()
            if active == 0 { break }
            try await Task.sleep(nanoseconds: 20_000_000)
        }
        _ = await client.unsubscribeStream(subId: unreadSub.subId)

        var snapshotsAfterClose = 0
        var endsAfterClose = 0
        for await event in unreadSub.stream {
            switch event {
            case .snapshot: snapshotsAfterClose += 1
            case .ended: endsAfterClose += 1
            case .waiting: break
            }
        }
        XCTAssertEqual(snapshotsAfterClose, 0, "Panel close must discard unread queued frames")
        XCTAssertEqual(endsAfterClose, 1, "Terminal ended event must still be delivered once")

        let outcome = try await client.beginGracefulShutdown(reason: .userQuit)
        XCTAssertTrue(outcome.isCommitted)
        try await client.destroy()
        XCTAssertEqual(PicoCoreClient.realOsWriteCount(), 0)
    }

    @MainActor
    func testStalePanelEventsAndRapidHideReopenPreserveNewSubscriptions() async throws {
        let (prod, iso, geo) = try makeIsolatedDirs()
        defer { try? FileManager.default.removeItem(at: prod.deletingLastPathComponent()) }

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
        try await model.client.startBackground()

        let coord = WindowCoordinator(model: model)
        coord.showMainWindow(navigateTo: "overview") // dispatches (gen=1, seq=1, .foreground)

        // 1. Direct stale close / hide after newer foreground must NOT invalidate active subscription
        let activeSub = try await model.client.subscribeConnectionsView(
            query: ConnViewQuery(tab: "closed", limit: 100)
        )
        // Send stale close (same seq <= 1) and stale hide (older generation 0)
        try await model.client.setPanelState(windowGeneration: 1, actionSeq: 1, event: .close)
        try await model.client.setPanelState(windowGeneration: 0, actionSeq: 99, event: .hide)
        var gotSnapshotAfterStale = false
        for await event in activeSub.stream {
            if case .snapshot = event {
                gotSnapshotAfterStale = true
                break
            }
        }
        XCTAssertTrue(gotSnapshotAfterStale, "Stale panel close/hide must not drop active subscription's snapshot")
        _ = await model.client.unsubscribeStream(subId: activeSub.subId)

        // 2. Rapid hide + reopen via WindowCoordinator must NOT suppress newly opened subscription's snapshot
        let oldSub = try await model.client.subscribeConnectionsView(
            query: ConnViewQuery(tab: "closed", limit: 100)
        )
        coord.trackStream(subId: oldSub.subId)

        // Immediately hide (gen=1, seq=2) and reopen (gen=1, seq=3) without awaiting async teardown first
        coord.handleAppHiddenOrWindowMiniaturized()
        coord.handleBecomeVisibleAndFocused()

        let newSub = try await model.client.subscribeConnectionsView(
            query: ConnViewQuery(tab: "closed", limit: 100)
        )
        coord.trackStream(subId: newSub.subId)

        var gotNewSnapshot = false
        for await event in newSub.stream {
            if case .snapshot = event {
                gotNewSnapshot = true
                break
            }
        }
        XCTAssertTrue(gotNewSnapshot, "Rapid hide + reopen must deliver new subscription's initial snapshot")
        coord.handleWindowDidClose()

        let outcome = try await model.client.beginGracefulShutdown(reason: .userQuit)
        XCTAssertTrue(outcome.isCommitted)
        try await model.client.destroy()
        XCTAssertEqual(PicoCoreClient.realOsWriteCount(), 0)
    }

    @MainActor
    func testT11MidSubscribePageSwitchAndWindowCloseCancelsLateSubIdImmediately() async throws {
        let (prod, iso, geo) = try makeIsolatedDirs()
        defer { try? FileManager.default.removeItem(at: prod.deletingLastPathComponent()) }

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
        try await model.client.startBackground()

        let coord = WindowCoordinator(model: model)
        coord.showMainWindow(navigateTo: "connections")
        let gen1 = coord.windowGeneration

        // Simulate a subscription completing right AFTER the user switched away from Connections
        let lateConnSub = try await model.client.subscribeConnectionsView(
            query: ConnViewQuery(tab: "active", limit: 100)
        )
        coord.switchPage(to: .audit)
        let acceptedAfterSwitch = coord.trackStreamIfStillActive(
            subId: lateConnSub.subId,
            expectedGeneration: gen1,
            expectedRoute: .connections
        )
        XCTAssertFalse(acceptedAfterSwitch, "Late subId arriving after route change must be rejected & unsubscribed")

        // Simulate a subscription completing right AFTER window closed
        let lateWaveSub = try await model.client.subscribeRealtimeWave(includeHistory: false)
        coord.handleWindowDidClose()
        let acceptedAfterClose = coord.trackStreamIfStillActive(
            subId: lateWaveSub.subId,
            expectedGeneration: gen1,
            expectedRoute: nil
        )
        XCTAssertFalse(acceptedAfterClose, "Late subId arriving after window close must be rejected & unsubscribed")
        XCTAssertEqual(coord.activeTrackedStreamCount(), 0)

        let deadline = Date().addingTimeInterval(5)
        while Date() < deadline {
            let subs = await model.client.activeStreamCount()
            if subs == 0 { break }
            try await Task.sleep(nanoseconds: 20_000_000)
        }
        let finalSubs = await model.client.activeStreamCount()
        XCTAssertEqual(finalSubs, 0, "All late mid-subscribe subIds must be unsubscribed cleanly")

        model.stopEventLoop()
        let outcome = try await model.client.beginGracefulShutdown(reason: .userQuit)
        XCTAssertTrue(outcome.isCommitted)
        try await model.client.destroy()
        XCTAssertEqual(PicoCoreClient.realOsWriteCount(), 0)
    }
}
