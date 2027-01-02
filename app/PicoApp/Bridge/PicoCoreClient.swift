import CPicoFFI
import Foundation

public enum PicoTimeoutPolicy: Sendable, Equatable {
    /// Cancellable read/query: on timeout sends `pico_cancel` and resolves once terminal state arrives.
    case cancellable(seconds: Double)
    /// Non-interruptible write/commit: never cancels in-flight commit; invokes optional slow-hint notice and waits for truth.
    case nonInterruptibleWrite(hintSeconds: Double)
}

public enum PicoPanelEventKindSwift: UInt32, Sendable {
    case foreground = 0
    case blur = 1
    case hide = 2
    case close = 3
    case wake = 4
}

public enum PicoShutdownReasonSwift: UInt32, Sendable {
    case userQuit = 0
    case restart = 1
    case update = 2
    case signal = 3
}

/// Stream-owned lifetime token guaranteeing Rust unsubscription & channel invalidation
/// whenever the owning `AsyncStream` is dropped, broken out of, or its consuming task is cancelled.
private final class StreamLifetimeToken: @unchecked Sendable {
    private let lock = NSLock()
    private var unsubscribed = false
    private let handle: UInt64
    private let subId: UInt64
    private let invalidateChannel: @Sendable () -> Void

    init(handle: UInt64, subId: UInt64, invalidateChannel: @escaping @Sendable () -> Void) {
        self.handle = handle
        self.subId = subId
        self.invalidateChannel = invalidateChannel
    }

    func disarm() {
        lock.lock()
        unsubscribed = true
        lock.unlock()
    }

    func unsubscribeIfNeeded() {
        lock.lock()
        if unsubscribed {
            lock.unlock()
            return
        }
        unsubscribed = true
        lock.unlock()
        invalidateChannel()
        FFIRouter.shared.invalidateSub(handle: handle, subId: subId)
        _ = pico_unsubscribe(handle, subId)
    }

    deinit {
        unsubscribeIfNeeded()
    }
}

public struct WaveSubscription: Sendable {
    public let subId: UInt64
    public let stream: AsyncStream<WaveStreamEvent>

    public init(subId: UInt64, stream: AsyncStream<WaveStreamEvent>) {
        self.subId = subId
        self.stream = stream
    }
}

public struct ConnectionsSubscription: Sendable {
    public let subId: UInt64
    public let stream: AsyncStream<ConnectionsStreamEvent>

    public init(subId: UInt64, stream: AsyncStream<ConnectionsStreamEvent>) {
        self.subId = subId
        self.stream = stream
    }
}

public struct MonitorSubscription: Sendable {
    public let subId: UInt64
    public let stream: AsyncStream<MonitorStreamEvent>

    public init(subId: UInt64, stream: AsyncStream<MonitorStreamEvent>) {
        self.subId = subId
        self.stream = stream
    }
}

/// Thread-safe monotonic `(windowGeneration, actionSeq)` gate mirroring Rust `PanelState::accept`
/// so stale panel hide/close events never invalidate newer subscriptions and UI lifecycle transitions
/// apply synchronously in strict FIFO order.
private final class PanelStateGate: @unchecked Sendable {
    private let lock = NSLock()
    private var handle: UInt64 = 0
    private var lastGeneration: UInt64 = 0
    private var lastActionSeq: UInt64 = 0

    func bind(handle: UInt64) {
        lock.lock()
        self.handle = handle
        self.lastGeneration = 0
        self.lastActionSeq = 0
        lock.unlock()
    }

    func reset() {
        lock.lock()
        self.handle = 0
        self.lastGeneration = 0
        self.lastActionSeq = 0
        lock.unlock()
    }

    func apply(
        windowGeneration: UInt64,
        actionSeq: UInt64,
        event: PicoPanelEventKindSwift
    ) throws {
        lock.lock()
        let currentHandle = self.handle
        guard currentHandle != 0 else {
            lock.unlock()
            throw PicoFFIError.invalidHandle
        }
        let accepted: Bool
        if event == .wake {
            accepted = true
        } else if windowGeneration < lastGeneration {
            accepted = false
        } else if windowGeneration == lastGeneration && actionSeq <= lastActionSeq {
            accepted = false
        } else {
            lastGeneration = windowGeneration
            lastActionSeq = actionSeq
            accepted = true
        }
        if accepted && (event == .close || event == .hide) {
            // Invalidate only streams that exist before this accepted hide/close completes.
            FFIRouter.shared.invalidateAllStreams(handle: currentHandle)
        }
        let rc = pico_set_panel_state(currentHandle, windowGeneration, actionSeq, event.rawValue)
        lock.unlock()

        guard rc == Int32(PICO_STATUS_OK.rawValue) else {
            throw PicoFFIError.from(status: rc, code: "set_panel_state_failed")
        }
    }
}

/// Actor owning a single active Rust core handle, request continuation state machine,
/// bounded push streams, and coalesced host events.
public actor PicoCoreClient {
    public typealias SlowWriteHintHandler = @Sendable (String) -> Void

    private struct PendingRequestRecord {
        let operation: String
        let cancellable: Bool
        var continuation: CheckedContinuation<Data, Error>?
        var cancelledBeforeAccept: Bool = false
        var accepted: Bool = false
        var completed: Bool = false
        var timerTask: Task<Void, Never>?
    }

    public private(set) var handle: UInt64 = 0
    public private(set) var initResult: PicoInitResult?
    public private(set) var isStarted: Bool = false
    public private(set) var isDestroyed: Bool = false

    private var nextInitToken: UInt64 = 1
    private var nextRequestId: UInt64 = 1
    private var nextSubId: UInt64 = 1
    private var nextShutdownRound: UInt64 = 1

    private var pendingRequests: [UInt64: PendingRequestRecord] = [:]
    private var hostEventListeners: [UUID: AsyncStream<PicoHostEvent>.Continuation] = [:]
    private var slowWriteHintHandler: SlowWriteHintHandler?
    private let panelGate = PanelStateGate()

    public init() {}

    public static func verifyABI() throws {
        let actual = pico_abi_version()
        let expected = UInt32(PICO_ABI_VERSION_V1)
        if actual != expected {
            throw PicoFFIError.abiMismatch(expected: expected, actual: actual)
        }
    }

    public static func realOsWriteCount() -> UInt64 {
        pico_real_os_write_count()
    }

    public func setSlowWriteHintHandler(_ handler: SlowWriteHintHandler?) {
        self.slowWriteHintHandler = handler
    }

    public func hostEvents() -> AsyncStream<PicoHostEvent> {
        let id = UUID()
        return AsyncStream(bufferingPolicy: .bufferingNewest(64)) { continuation in
            hostEventListeners[id] = continuation
            continuation.onTermination = { [weak self] _ in
                Task { await self?.removeHostEventListener(id: id) }
            }
        }
    }

    private func removeHostEventListener(id: UUID) {
        hostEventListeners.removeValue(forKey: id)
    }

    private func broadcastHostEvent(_ event: PicoHostEvent) {
        for (_, cont) in hostEventListeners {
            cont.yield(event)
        }
    }

    // MARK: - Lifecycle

    /// Runs `pico_init` off the main thread on a background GCD queue so directory lock / SQLite setup
    /// never blocks `@MainActor`.
    public func initialize(config: PicoInitConfig) async throws -> PicoInitResult {
        try Self.verifyABI()
        if handle != 0 {
            throw PicoFFIError.alreadyInitialized
        }

        let token = nextInitToken
        nextInitToken += 1
        let cfgData = try JSONEncoder().encode(config)

        let completion: FFIRouter.InitCompletion = await withCheckedContinuation { cont in
            DispatchQueue.global(qos: .userInitiated).async {
                FFIRouter.shared.clearInitResult(token: token)
                let rc: Int32 = cfgData.withUnsafeBytes { rawBuf in
                    let base = rawBuf.bindMemory(to: UInt8.self).baseAddress
                    return pico_init(
                        token,
                        base,
                        cfgData.count,
                        picoHostEventTrampoline,
                        picoInitResultTrampoline
                    )
                }
                if let res = FFIRouter.shared.takeInitResult(token: token) {
                    cont.resume(returning: res)
                } else {
                    cont.resume(returning: FFIRouter.InitCompletion(status: rc, handle: 0, payload: Data()))
                }
            }
        }

        guard completion.status == Int32(PICO_STATUS_OK.rawValue), completion.handle != 0 else {
            let code = decodeErrorCode(from: completion.payload)
            throw PicoFFIError.from(status: completion.status, code: code)
        }

        let decoded: PicoInitResult
        do {
            decoded = try JSONDecoder().decode(PicoInitResult.self, from: completion.payload)
        } catch {
            // Initialization succeeded in Rust but failed to decode in Swift — clean up handle safely.
            let h = completion.handle
            await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
                DispatchQueue.global(qos: .utility).async {
                    _ = pico_destroy(h)
                    c.resume()
                }
            }
            throw PicoFFIError.decodeFailed(operation: "pico_init")
        }

        self.handle = completion.handle
        self.panelGate.bind(handle: completion.handle)
        self.initResult = decoded
        self.isDestroyed = false

        let hostChannel = FFIRouter.HostEventChannel { [weak self] event in
            Task { await self?.broadcastHostEvent(event) }
        }
        FFIRouter.shared.registerHostChannel(handle: completion.handle, channel: hostChannel)

        return decoded
    }

    public func startBackground() throws {
        guard handle != 0 else { throw PicoFFIError.invalidHandle }
        let rc = pico_start_background(handle)
        guard rc == Int32(PICO_STATUS_OK.rawValue) else {
            throw PicoFFIError.from(status: rc, code: "start_background_failed")
        }
        isStarted = true
    }

    public func setPanelState(
        windowGeneration: UInt64,
        actionSeq: UInt64,
        event: PicoPanelEventKindSwift
    ) throws {
        try panelGate.apply(
            windowGeneration: windowGeneration,
            actionSeq: actionSeq,
            event: event
        )
    }

    /// Nonisolated synchronous panel-state dispatch sharing the same monotonic `(windowGeneration, actionSeq)`
    /// gate as `setPanelState`, preventing fire-and-forget async Tasks from reordering hide/close behind reopen.
    public nonisolated func setPanelStateImmediate(
        windowGeneration: UInt64,
        actionSeq: UInt64,
        event: PicoPanelEventKindSwift
    ) throws {
        try panelGate.apply(
            windowGeneration: windowGeneration,
            actionSeq: actionSeq,
            event: event
        )
    }

    public func notifySystemWake() throws {
        guard handle != 0 else { throw PicoFFIError.invalidHandle }
        let rc = pico_notify_system_wake(handle)
        guard rc == Int32(PICO_STATUS_OK.rawValue) else {
            throw PicoFFIError.from(status: rc, code: "notify_wake_failed")
        }
    }

    public func beginGracefulShutdown(reason: PicoShutdownReasonSwift) async throws -> ShutdownOutcome {
        let currentHandle = handle
        guard currentHandle != 0 else { throw PicoFFIError.invalidHandle }
        let roundId = nextShutdownRound
        nextShutdownRound += 1

        let completion: FFIRouter.ShutdownCompletion = try await withCheckedThrowingContinuation { cont in
            FFIRouter.shared.registerShutdown(handle: currentHandle, roundId: roundId) { res in
                cont.resume(returning: res)
            }
            let rc = pico_begin_graceful_shutdown(
                currentHandle,
                roundId,
                reason.rawValue,
                picoShutdownTrampoline
            )
            if rc != Int32(PICO_STATUS_ACCEPTED.rawValue) {
                FFIRouter.shared.removeShutdown(handle: currentHandle, roundId: roundId)
                cont.resume(throwing: PicoFFIError.from(status: rc, code: "shutdown_rejected"))
            }
        }

        guard completion.status == Int32(PICO_STATUS_OK.rawValue) else {
            let code = decodeErrorCode(from: completion.payload)
            throw PicoFFIError.from(status: completion.status, code: code)
        }
        do {
            return try JSONDecoder().decode(ShutdownOutcome.self, from: completion.payload)
        } catch {
            throw PicoFFIError.decodeFailed(operation: "pico_begin_graceful_shutdown")
        }
    }

    /// Destroys the Rust instance off the main thread and clears all Swift routes.
    public func destroy() async throws {
        let currentHandle = handle
        guard currentHandle != 0 else {
            if isDestroyed { return }
            throw PicoFFIError.invalidHandle
        }

        let rc: Int32 = await withCheckedContinuation { cont in
            DispatchQueue.global(qos: .userInitiated).async {
                let status = pico_destroy(currentHandle)
                cont.resume(returning: status)
            }
        }
        guard rc == Int32(PICO_STATUS_OK.rawValue) else {
            throw PicoFFIError.from(status: rc, code: "destroy_failed")
        }

        FFIRouter.shared.unregisterHandle(currentHandle)
        panelGate.reset()
        let leftover = pendingRequests
        pendingRequests.removeAll()
        for (_, rec) in leftover {
            rec.timerTask?.cancel()
            rec.continuation?.resume(throwing: PicoFFIError.invalidHandle)
        }
        for (_, cont) in hostEventListeners {
            cont.finish()
        }
        hostEventListeners.removeAll()
        handle = 0
        isStarted = false
        isDestroyed = true
    }

    public func pendingRequestCount() -> Int {
        let swiftPending = pendingRequests.count
        let rustPending = handle == 0 ? 0 : Int(pico_pending_request_count(handle))
        return max(swiftPending, rustPending)
    }

    public func activeStreamCount() -> Int {
        let swiftSubs = handle == 0 ? 0 : FFIRouter.shared.activeSubCount(handle: handle)
        let rustSubs = handle == 0 ? 0 : Int(pico_active_stream_count(handle))
        return max(swiftSubs, rustSubs)
    }

    /// Strictly isolated test-only fault injection helper (returns error in production).
    public func injectSimulatedFault(kind: UInt32) throws {
        guard handle != 0 else { throw PicoFFIError.invalidHandle }
        let rc = pico_inject_simulated_fault(handle, kind)
        guard rc == Int32(PICO_STATUS_OK.rawValue) else {
            throw PicoFFIError.from(status: rc, code: "inject_fault_rejected")
        }
    }

    // MARK: - Single-Resume Request State Machine

    typealias CRequestFn = @Sendable (
        UInt64,
        UInt64,
        UnsafePointer<UInt8>?,
        Int,
        PicoRequestCallback
    ) -> Int32

    func invokeJSON<Req: Encodable & Sendable, Res: Decodable & Sendable>(
        operation: String,
        input: Req,
        policy: PicoTimeoutPolicy,
        cFn: @escaping CRequestFn
    ) async throws -> Res {
        let payload = try JSONEncoder().encode(input)
        let data = try await executeRequest(
            operation: operation,
            payload: payload,
            policy: policy,
            cFn: cFn
        )
        return try decodeResponse(Res.self, from: data, operation: operation)
    }

    func invokeNoInput<Res: Decodable & Sendable>(
        operation: String,
        policy: PicoTimeoutPolicy,
        cFn: @escaping CRequestFn
    ) async throws -> Res {
        let data = try await executeRequest(
            operation: operation,
            payload: Data(),
            policy: policy,
            cFn: cFn
        )
        return try decodeResponse(Res.self, from: data, operation: operation)
    }

    func invokeRawJSON(
        operation: String,
        payload: Data,
        policy: PicoTimeoutPolicy,
        cFn: @escaping CRequestFn
    ) async throws -> Data {
        try await executeRequest(
            operation: operation,
            payload: payload,
            policy: policy,
            cFn: cFn
        )
    }

    func executeRequest(
        operation: String,
        payload: Data,
        policy: PicoTimeoutPolicy,
        cFn: @escaping CRequestFn
    ) async throws -> Data {
        // 1. Pre-registration cancellation check
        let cancellable: Bool
        switch policy {
        case .cancellable: cancellable = true
        case .nonInterruptibleWrite: cancellable = false
        }
        if cancellable && Task.isCancelled {
            throw PicoFFIError.cancelled
        }

        let currentHandle = handle
        guard currentHandle != 0 else {
            throw PicoFFIError.invalidHandle
        }

        let requestId = nextRequestId
        nextRequestId += 1

        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Data, Error>) in
                // Register BEFORE invoking C so an immediate callback on another thread always finds the slot.
                var record = PendingRequestRecord(
                    operation: operation,
                    cancellable: cancellable,
                    continuation: cont
                )

                // Schedule timeout / slow-write hint policy
                switch policy {
                case .cancellable(let seconds) where seconds > 0:
                    record.timerTask = Task { [weak self] in
                        try? await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))
                        guard !Task.isCancelled else { return }
                        await self?.handleRequestTimeout(requestId: requestId)
                    }
                case .nonInterruptibleWrite(let hintSeconds) where hintSeconds > 0:
                    record.timerTask = Task { [weak self] in
                        try? await Task.sleep(nanoseconds: UInt64(hintSeconds * 1_000_000_000))
                        guard !Task.isCancelled else { return }
                        await self?.emitSlowWriteHint(operation: operation)
                    }
                default:
                    break
                }

                pendingRequests[requestId] = record

                FFIRouter.shared.registerRequest(handle: currentHandle, requestId: requestId) { [weak self] completion in
                    Task { await self?.completeRequestFromCallback(requestId: requestId, completion: completion) }
                }

                let rc: Int32 = payload.withUnsafeBytes { rawBuf in
                    let ptr = payload.isEmpty ? nil : rawBuf.bindMemory(to: UInt8.self).baseAddress
                    return cFn(currentHandle, requestId, ptr, payload.count, picoRequestTrampoline)
                }

                if rc != Int32(PICO_STATUS_ACCEPTED.rawValue) {
                    // Synchronous rejection: Rust will NEVER call back. Complete once immediately.
                    FFIRouter.shared.removeRequest(handle: currentHandle, requestId: requestId)
                    finishRequest(
                        requestId: requestId,
                        result: .failure(PicoFFIError.from(status: rc, code: "sync_rejected"))
                    )
                } else {
                    if var rec = pendingRequests[requestId] {
                        rec.accepted = true
                        let shouldCancelNow = rec.cancelledBeforeAccept && rec.cancellable
                        pendingRequests[requestId] = rec
                        if shouldCancelNow {
                            _ = pico_cancel(currentHandle, requestId)
                        }
                    }
                }
            }
        } onCancel: {
            Task { await self.cancelRequest(requestId: requestId) }
        }
    }

    private func emitSlowWriteHint(operation: String) {
        slowWriteHintHandler?(operation)
    }

    private func handleRequestTimeout(requestId: UInt64) {
        guard let rec = pendingRequests[requestId], !rec.completed else { return }
        if rec.cancellable && handle != 0 {
            _ = pico_cancel(handle, requestId)
            // Schedule a fallback completion only if Rust fails to reply within 2s after cancel
            Task { [weak self] in
                try? await Task.sleep(nanoseconds: 2_000_000_000)
                await self?.finishRequest(
                    requestId: requestId,
                    result: .failure(PicoFFIError.timeout(operation: rec.operation))
                )
            }
        }
    }

    public func cancelRequest(requestId: UInt64) {
        guard var rec = pendingRequests[requestId], !rec.completed else { return }
        guard rec.cancellable else { return }
        if rec.accepted && handle != 0 {
            _ = pico_cancel(handle, requestId)
        } else {
            rec.cancelledBeforeAccept = true
            pendingRequests[requestId] = rec
        }
    }

    private func completeRequestFromCallback(
        requestId: UInt64,
        completion: FFIRouter.RequestCompletion
    ) {
        if completion.status == Int32(PICO_STATUS_OK.rawValue) {
            finishRequest(requestId: requestId, result: .success(completion.payload))
        } else {
            let err = PicoFFIError.from(status: completion.status, code: completion.code)
            finishRequest(requestId: requestId, result: .failure(err))
        }
    }

    /// Single terminal funnel guaranteeing CheckedContinuation is resumed AT MOST ONCE.
    private func finishRequest(requestId: UInt64, result: Result<Data, Error>) {
        guard var rec = pendingRequests.removeValue(forKey: requestId), !rec.completed else {
            return
        }
        rec.completed = true
        rec.timerTask?.cancel()
        if let cont = rec.continuation {
            rec.continuation = nil
            cont.resume(with: result)
        }
    }

    func decodeResponse<Res: Decodable>(
        _ type: Res.Type,
        from data: Data,
        operation: String
    ) throws -> Res {
        if Res.self == EmptyResponse.self {
            return EmptyResponse() as! Res
        }
        do {
            return try JSONDecoder().decode(Res.self, from: data)
        } catch {
            throw PicoFFIError.decodeFailed(operation: operation)
        }
    }

    private func decodeErrorCode(from data: Data) -> String {
        guard !data.isEmpty,
              let val = try? JSONDecoder().decode(JSONValue.self, from: data),
              let code = val["code"]?.stringValue
        else {
            return "unknown_error"
        }
        return code
    }

    // MARK: - Bounded Push Streams (3 Pull-Driven Bounded Streams + Idempotent Unsubscribe)

    public func subscribeRealtimeWave(includeHistory: Bool = true) throws -> WaveSubscription {
        let currentHandle = handle
        guard currentHandle != 0 else { throw PicoFFIError.invalidHandle }
        let subId = nextSubId
        nextSubId += 1

        let channel = FFIRouter.WaveSubChannel(onRustEnd: {
            FFIRouter.shared.removeSub(handle: currentHandle, subId: subId)
        })
        let token = StreamLifetimeToken(handle: currentHandle, subId: subId) {
            channel.invalidate()
        }
        FFIRouter.shared.registerWaveSub(handle: currentHandle, subId: subId, channel: channel)

        let rc = pico_subscribe_wave(
            currentHandle,
            subId,
            includeHistory,
            picoWaveInitTrampoline,
            picoWaveTickTrampoline,
            picoStreamEndTrampoline
        )
        if rc != Int32(PICO_STATUS_ACCEPTED.rawValue) {
            token.disarm()
            FFIRouter.shared.removeSub(handle: currentHandle, subId: subId)
            channel.cancelConsumer()
            throw PicoFFIError.from(status: rc, code: "subscribe_wave_rejected")
        }

        let stream = AsyncStream<WaveStreamEvent>(
            unfolding: {
                _ = token
                return await channel.nextEvent()
            },
            onCancel: {
                channel.cancelConsumer()
                token.unsubscribeIfNeeded()
            }
        )
        return WaveSubscription(subId: subId, stream: stream)
    }

    public func subscribeConnectionsView(query: ConnViewQuery) throws -> ConnectionsSubscription {
        let currentHandle = handle
        guard currentHandle != 0 else { throw PicoFFIError.invalidHandle }
        let subId = nextSubId
        nextSubId += 1
        let queryData = try JSONEncoder().encode(query)

        let channel = FFIRouter.ConnsSubChannel(onRustEnd: {
            FFIRouter.shared.removeSub(handle: currentHandle, subId: subId)
        })
        let token = StreamLifetimeToken(handle: currentHandle, subId: subId) {
            channel.invalidate()
        }
        FFIRouter.shared.registerConnsSub(handle: currentHandle, subId: subId, channel: channel)

        let rc: Int32 = queryData.withUnsafeBytes { rawBuf in
            let ptr = rawBuf.bindMemory(to: UInt8.self).baseAddress
            return pico_subscribe_conns(
                currentHandle,
                subId,
                ptr,
                queryData.count,
                picoConnsFrameTrampoline,
                picoStreamEndTrampoline
            )
        }
        if rc != Int32(PICO_STATUS_ACCEPTED.rawValue) {
            token.disarm()
            FFIRouter.shared.removeSub(handle: currentHandle, subId: subId)
            channel.cancelConsumer()
            throw PicoFFIError.from(status: rc, code: "subscribe_conns_rejected")
        }

        let stream = AsyncStream<ConnectionsStreamEvent>(
            unfolding: {
                _ = token
                return await channel.nextEvent()
            },
            onCancel: {
                channel.cancelConsumer()
                token.unsubscribeIfNeeded()
            }
        )
        return ConnectionsSubscription(subId: subId, stream: stream)
    }

    public func subscribeSystemMonitor() throws -> MonitorSubscription {
        let currentHandle = handle
        guard currentHandle != 0 else { throw PicoFFIError.invalidHandle }
        let subId = nextSubId
        nextSubId += 1

        let channel = FFIRouter.MonitorSubChannel(onRustEnd: {
            FFIRouter.shared.removeSub(handle: currentHandle, subId: subId)
        })
        let token = StreamLifetimeToken(handle: currentHandle, subId: subId) {
            channel.invalidate()
        }
        FFIRouter.shared.registerMonitorSub(handle: currentHandle, subId: subId, channel: channel)

        let rc = pico_subscribe_monitor(
            currentHandle,
            subId,
            picoMonitorInitTrampoline,
            picoMonitorFrameTrampoline,
            picoStreamEndTrampoline
        )
        if rc != Int32(PICO_STATUS_ACCEPTED.rawValue) {
            token.disarm()
            FFIRouter.shared.removeSub(handle: currentHandle, subId: subId)
            channel.cancelConsumer()
            throw PicoFFIError.from(status: rc, code: "subscribe_monitor_rejected")
        }

        let stream = AsyncStream<MonitorStreamEvent>(
            unfolding: {
                _ = token
                return await channel.nextEvent()
            },
            onCancel: {
                channel.cancelConsumer()
                token.unsubscribeIfNeeded()
            }
        )
        return MonitorSubscription(subId: subId, stream: stream)
    }

    @discardableResult
    public func unsubscribeStream(subId: UInt64) -> Bool {
        guard handle != 0, subId != 0 else { return false }
        FFIRouter.shared.invalidateSub(handle: handle, subId: subId)
        return pico_unsubscribe(handle, subId) == Int32(PICO_STATUS_OK.rawValue)
    }
}
