import CPicoFFI
import Foundation

/// Global static C callback router.
/// Never passes Swift object pointers across C; routes exclusively by numeric handle/token/request/sub IDs
/// and copies every borrowed C byte buffer synchronously inside the callback before returning.
final class FFIRouter: @unchecked Sendable {
    static let shared = FFIRouter()

    struct RequestCompletion: Sendable {
        let status: Int32
        let code: String
        let payload: Data
    }

    struct InitCompletion: Sendable {
        let status: Int32
        let handle: UInt64
        let payload: Data
    }

    struct ShutdownCompletion: Sendable {
        let status: Int32
        let payload: Data
    }

    /// Pull-driven bounded wave subscription channel: max 60 pending ticks, dedup by `ts`,
    /// overflow triggers `.resyncRequired`, zero unbounded intermediate buffering, and immediate
    /// discard of queued frames upon `invalidate()` / unsubscribe.
    final class WaveSubChannel: @unchecked Sendable {
        private enum PopAction {
            case finish
            case emitInit(Int32, Data, Int64)
            case emitOverflow(Int)
            case emitTick(PicoWaveTick)
            case emitEnd(Int32, String)
            case wait
        }

        private let lock = NSLock()
        private var initData: (Int32, Data)?
        private var initDelivered = false
        private var latestTickTs: Int64 = Int64.min
        private var tickQueue: [PicoWaveTick] = []
        private var overflowDropped: Int = 0
        private var endEvent: (Int32, String)?
        private var endDelivered = false
        private var invalid = false
        private var consumerCancelled = false
        private var waiter: CheckedContinuation<Void, Never>?
        private let onRustEnd: @Sendable () -> Void

        init(onRustEnd: @escaping @Sendable () -> Void) {
            self.onRustEnd = onRustEnd
        }

        func invalidate() {
            lock.lock()
            invalid = true
            initData = nil
            tickQueue.removeAll(keepingCapacity: false)
            overflowDropped = 0
            let w = hasPendingWorkLocked() ? takeWaiterLocked() : nil
            lock.unlock()
            w?.resume()
        }

        func cancelConsumer() {
            lock.lock()
            consumerCancelled = true
            invalid = true
            initData = nil
            tickQueue.removeAll(keepingCapacity: false)
            overflowDropped = 0
            let w = takeWaiterLocked()
            lock.unlock()
            w?.resume()
        }

        func receiveInit(status: Int32, data: Data) {
            lock.lock()
            if !invalid && !consumerCancelled && !initDelivered {
                initData = (status, data)
            }
            let w = hasPendingWorkLocked() ? takeWaiterLocked() : nil
            lock.unlock()
            w?.resume()
        }

        func receiveTick(_ tick: PicoWaveTick) {
            lock.lock()
            if invalid || consumerCancelled || endEvent != nil {
                lock.unlock()
                return
            }
            if let lastIdx = tickQueue.indices.last, tickQueue[lastIdx].ts == tick.ts {
                tickQueue[lastIdx] = tick
            } else {
                if tickQueue.count >= 60 {
                    tickQueue.removeFirst()
                    overflowDropped += 1
                }
                tickQueue.append(tick)
            }
            if tick.ts > latestTickTs {
                latestTickTs = tick.ts
            }
            let w = takeWaiterLocked()
            lock.unlock()
            w?.resume()
        }

        func receiveEnd(status: Int32, reason: String) {
            lock.lock()
            let firstEnd = (endEvent == nil)
            invalid = true
            initData = nil
            tickQueue.removeAll(keepingCapacity: false)
            overflowDropped = 0
            if firstEnd {
                endEvent = (status, reason)
            }
            let w = takeWaiterLocked()
            lock.unlock()
            if firstEnd {
                onRustEnd()
            }
            w?.resume()
        }

        func nextEvent() async -> WaveStreamEvent? {
            let decoder = JSONDecoder()
            while true {
                switch popAction() {
                case .finish:
                    return nil
                case .emitInit(let st, let rawInit, _):
                    if st == Int32(PICO_STATUS_OK.rawValue),
                       let parsed = try? decoder.decode(WaveSubInit.self, from: rawInit) {
                        return .initialized(parsed)
                    }
                    continue
                case .emitOverflow(let dropped):
                    return .resyncRequired(droppedCount: dropped)
                case .emitTick(let tick):
                    return .tick(tick)
                case .emitEnd(let st, let reason):
                    return .ended(status: st, reason: reason)
                case .wait:
                    await waitForSignal()
                }
            }
        }

        private func hasPendingWorkLocked() -> Bool {
            if consumerCancelled || endDelivered {
                return true
            }
            if invalid {
                return endEvent != nil
            }
            return initData != nil || overflowDropped > 0 || !tickQueue.isEmpty || endEvent != nil
        }

        private func takeWaiterLocked() -> CheckedContinuation<Void, Never>? {
            let w = waiter
            waiter = nil
            return w
        }

        private func popAction() -> PopAction {
            lock.lock()
            defer { lock.unlock() }
            if consumerCancelled || endDelivered {
                return .finish
            }
            if invalid {
                initData = nil
                tickQueue.removeAll(keepingCapacity: false)
                overflowDropped = 0
                if let (st, reason) = endEvent {
                    endDelivered = true
                    return .emitEnd(st, reason)
                }
                return .wait
            }
            if let (st, rawInit) = initData {
                initData = nil
                initDelivered = true
                return .emitInit(st, rawInit, latestTickTs)
            }
            if overflowDropped > 0 {
                let dropped = overflowDropped
                overflowDropped = 0
                return .emitOverflow(dropped)
            }
            if !tickQueue.isEmpty {
                return .emitTick(tickQueue.removeFirst())
            }
            if let (st, reason) = endEvent {
                endDelivered = true
                return .emitEnd(st, reason)
            }
            return .wait
        }

        private func waitForSignal() async {
            await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
                lock.lock()
                if hasPendingWorkLocked() {
                    lock.unlock()
                    cont.resume()
                } else {
                    waiter = cont
                    lock.unlock()
                }
            }
        }
    }

    /// Pull-driven bounded connections channel: keeps at most ONE latest raw snapshot in memory,
    /// coalesces bursts in-place without eager decoding, and wipes unread snapshots immediately
    /// on `invalidate()` / unsubscribe.
    final class ConnsSubChannel: @unchecked Sendable {
        private enum PopAction {
            case finish
            case emitFrame(Data)
            case emitEnd(Int32, String)
            case wait
        }

        private let lock = NSLock()
        private var pendingFrame: Data?
        private var endEvent: (Int32, String)?
        private var endDelivered = false
        private var invalid = false
        private var consumerCancelled = false
        private var waiter: CheckedContinuation<Void, Never>?
        private let onRustEnd: @Sendable () -> Void

        init(onRustEnd: @escaping @Sendable () -> Void) {
            self.onRustEnd = onRustEnd
        }

        func invalidate() {
            lock.lock()
            invalid = true
            pendingFrame = nil
            let w = hasPendingWorkLocked() ? takeWaiterLocked() : nil
            lock.unlock()
            w?.resume()
        }

        func cancelConsumer() {
            lock.lock()
            consumerCancelled = true
            invalid = true
            pendingFrame = nil
            let w = takeWaiterLocked()
            lock.unlock()
            w?.resume()
        }

        func receiveFrame(_ data: Data) {
            lock.lock()
            if invalid || consumerCancelled || endEvent != nil {
                lock.unlock()
                return
            }
            // Latest snapshot only — never accumulates a backlog.
            pendingFrame = data
            let w = takeWaiterLocked()
            lock.unlock()
            w?.resume()
        }

        func receiveEnd(status: Int32, reason: String) {
            lock.lock()
            let firstEnd = (endEvent == nil)
            invalid = true
            pendingFrame = nil
            if firstEnd {
                endEvent = (status, reason)
            }
            let w = takeWaiterLocked()
            lock.unlock()
            if firstEnd {
                onRustEnd()
            }
            w?.resume()
        }

        func nextEvent() async -> ConnectionsStreamEvent? {
            let decoder = JSONDecoder()
            while true {
                switch popAction() {
                case .finish:
                    return nil
                case .emitFrame(let raw):
                    if let items = try? decoder.decode([LiveConnItem].self, from: raw) {
                        return .snapshot(items)
                    }
                    continue
                case .emitEnd(let st, let reason):
                    return .ended(status: st, reason: reason)
                case .wait:
                    await waitForSignal()
                }
            }
        }

        private func hasPendingWorkLocked() -> Bool {
            if consumerCancelled || endDelivered {
                return true
            }
            if invalid {
                return endEvent != nil
            }
            return pendingFrame != nil || endEvent != nil
        }

        private func takeWaiterLocked() -> CheckedContinuation<Void, Never>? {
            let w = waiter
            waiter = nil
            return w
        }

        private func popAction() -> PopAction {
            lock.lock()
            defer { lock.unlock() }
            if consumerCancelled || endDelivered {
                return .finish
            }
            if invalid {
                pendingFrame = nil
                if let (st, reason) = endEvent {
                    endDelivered = true
                    return .emitEnd(st, reason)
                }
                return .wait
            }
            if let raw = pendingFrame {
                pendingFrame = nil
                return .emitFrame(raw)
            }
            if let (st, reason) = endEvent {
                endDelivered = true
                return .emitEnd(st, reason)
            }
            return .wait
        }

        private func waitForSignal() async {
            await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
                lock.lock()
                if hasPendingWorkLocked() {
                    lock.unlock()
                    cont.resume()
                } else {
                    waiter = cont
                    lock.unlock()
                }
            }
        }
    }

    /// Pull-driven bounded monitor channel: strictly 1 pending frame, tracks epoch/seq continuity,
    /// flags resync on drop or seq gap, and immediately clears buffered frames on `invalidate()`.
    final class MonitorSubChannel: @unchecked Sendable {
        private enum PopAction {
            case finish
            case emitInit(Int32, Data)
            case emitDropped
            case emitFrame(Data, UInt64?, UInt64?)
            case emitEnd(Int32, String)
            case wait
        }

        private let lock = NSLock()
        private var initData: (Int32, Data)?
        private var pendingFrame: Data?
        private var droppedFrames: Int = 0
        private var expectedEpoch: UInt64?
        private var lastSeq: UInt64?
        private var endEvent: (Int32, String)?
        private var endDelivered = false
        private var invalid = false
        private var consumerCancelled = false
        private var waiter: CheckedContinuation<Void, Never>?
        private let onRustEnd: @Sendable () -> Void

        init(onRustEnd: @escaping @Sendable () -> Void) {
            self.onRustEnd = onRustEnd
        }

        func invalidate() {
            lock.lock()
            invalid = true
            initData = nil
            pendingFrame = nil
            droppedFrames = 0
            let w = hasPendingWorkLocked() ? takeWaiterLocked() : nil
            lock.unlock()
            w?.resume()
        }

        func cancelConsumer() {
            lock.lock()
            consumerCancelled = true
            invalid = true
            initData = nil
            pendingFrame = nil
            droppedFrames = 0
            let w = takeWaiterLocked()
            lock.unlock()
            w?.resume()
        }

        func receiveInit(status: Int32, data: Data) {
            lock.lock()
            if !invalid && !consumerCancelled {
                initData = (status, data)
            }
            let w = hasPendingWorkLocked() ? takeWaiterLocked() : nil
            lock.unlock()
            w?.resume()
        }

        func receiveFrame(_ data: Data) {
            lock.lock()
            if invalid || consumerCancelled || endEvent != nil {
                lock.unlock()
                return
            }
            if pendingFrame != nil {
                droppedFrames += 1
            }
            pendingFrame = data
            let w = takeWaiterLocked()
            lock.unlock()
            w?.resume()
        }

        func receiveEnd(status: Int32, reason: String) {
            lock.lock()
            let firstEnd = (endEvent == nil)
            invalid = true
            initData = nil
            pendingFrame = nil
            droppedFrames = 0
            if firstEnd {
                endEvent = (status, reason)
            }
            let w = takeWaiterLocked()
            lock.unlock()
            if firstEnd {
                onRustEnd()
            }
            w?.resume()
        }

        func nextEvent() async -> MonitorStreamEvent? {
            let decoder = JSONDecoder()
            while true {
                switch popAction() {
                case .finish:
                    return nil
                case .emitInit(let st, let rawInit):
                    if st == Int32(PICO_STATUS_OK.rawValue),
                       let val = try? decoder.decode(JSONValue.self, from: rawInit) {
                        recordInitEpoch(val["epoch"]?.uint64Value)
                        return .initialized(val)
                    }
                    continue
                case .emitDropped:
                    return .resyncRequired(reason: "frame_dropped")
                case .emitFrame(let raw, let epochExpected, let prevSeq):
                    if let val = try? decoder.decode(JSONValue.self, from: raw) {
                        if let e = val["epoch"]?.uint64Value, let exp = epochExpected, e != exp {
                            continue
                        }
                        let isFull = val["history"]?["full"]?.boolValue ?? false
                        if let seq = val["seq"]?.uint64Value {
                            if !isFull, let prev = prevSeq, seq > prev + 1 {
                                return .resyncRequired(reason: "seq_gap")
                            }
                            recordSeq(seq)
                        }
                        return .frame(val)
                    }
                    continue
                case .emitEnd(let st, let reason):
                    return .ended(status: st, reason: reason)
                case .wait:
                    await waitForSignal()
                }
            }
        }

        private func recordInitEpoch(_ epoch: UInt64?) {
            lock.lock()
            expectedEpoch = epoch
            lastSeq = nil
            lock.unlock()
        }

        private func recordSeq(_ seq: UInt64) {
            lock.lock()
            lastSeq = seq
            lock.unlock()
        }

        private func hasPendingWorkLocked() -> Bool {
            if consumerCancelled || endDelivered {
                return true
            }
            if invalid {
                return endEvent != nil
            }
            return initData != nil || droppedFrames > 0 || pendingFrame != nil || endEvent != nil
        }

        private func takeWaiterLocked() -> CheckedContinuation<Void, Never>? {
            let w = waiter
            waiter = nil
            return w
        }

        private func popAction() -> PopAction {
            lock.lock()
            defer { lock.unlock() }
            if consumerCancelled || endDelivered {
                return .finish
            }
            if invalid {
                initData = nil
                pendingFrame = nil
                droppedFrames = 0
                if let (st, reason) = endEvent {
                    endDelivered = true
                    return .emitEnd(st, reason)
                }
                return .wait
            }
            if let (st, rawInit) = initData {
                initData = nil
                return .emitInit(st, rawInit)
            }
            if droppedFrames > 0 {
                droppedFrames = 0
                pendingFrame = nil
                return .emitDropped
            }
            if let raw = pendingFrame {
                pendingFrame = nil
                return .emitFrame(raw, expectedEpoch, lastSeq)
            }
            if let (st, reason) = endEvent {
                endDelivered = true
                return .emitEnd(st, reason)
            }
            return .wait
        }

        private func waitForSignal() async {
            await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
                lock.lock()
                if hasPendingWorkLocked() {
                    lock.unlock()
                    cont.resume()
                } else {
                    waiter = cont
                    lock.unlock()
                }
            }
        }
    }

    /// Coalesced host event dispatcher: merges burst state updates by type before forwarding.
    final class HostEventChannel: @unchecked Sendable {
        private let lock = NSLock()
        private var coreEvent: PicoHostEvent?
        private var profileEvent: PicoHostEvent?
        private var sysproxyEvent: PicoHostEvent?
        private var settingsEvent: PicoHostEvent?
        private var trayEvent: PicoHostEvent?
        private var iconEvent: PicoHostEvent?
        private var vetoEvents: [PicoHostEvent] = []
        private var draining = false
        private let onEmit: @Sendable (PicoHostEvent) -> Void

        init(onEmit: @escaping @Sendable (PicoHostEvent) -> Void) {
            self.onEmit = onEmit
        }

        func receive(rawData: Data) {
            guard let event = try? PicoHostEvent.decode(from: rawData) else { return }
            lock.lock()
            switch event {
            case .coreStateChanged: coreEvent = event
            case .profilesUpdated: profileEvent = event
            case .sysProxyStateChanged: sysproxyEvent = event
            case .settingsChanged: settingsEvent = event
            case .traySnapshotUpdated: trayEvent = event
            case .iconCacheInvalidated: iconEvent = event
            case .shutdownVetoed: vetoEvents.append(event)
            case .unknown: break
            }
            let shouldSchedule = !draining
            if shouldSchedule { draining = true }
            lock.unlock()
            if shouldSchedule {
                DispatchQueue.global(qos: .userInitiated).async { [weak self] in
                    self?.drain()
                }
            }
        }

        private func drain() {
            while true {
                lock.lock()
                var batch: [PicoHostEvent] = []
                if let e = coreEvent { batch.append(e); coreEvent = nil }
                if let e = profileEvent { batch.append(e); profileEvent = nil }
                if let e = sysproxyEvent { batch.append(e); sysproxyEvent = nil }
                if let e = settingsEvent { batch.append(e); settingsEvent = nil }
                if let e = trayEvent { batch.append(e); trayEvent = nil }
                if let e = iconEvent { batch.append(e); iconEvent = nil }
                if !vetoEvents.isEmpty {
                    batch.append(contentsOf: vetoEvents)
                    vetoEvents.removeAll(keepingCapacity: true)
                }
                if batch.isEmpty {
                    draining = false
                    lock.unlock()
                    return
                }
                lock.unlock()
                for ev in batch {
                    onEmit(ev)
                }
            }
        }
    }

    private struct RequestKey: Hashable {
        let handle: UInt64
        let requestId: UInt64
    }

    private struct SubKey: Hashable {
        let handle: UInt64
        let subId: UInt64
    }

    private struct ShutdownKey: Hashable {
        let handle: UInt64
        let roundId: UInt64
    }

    private let lock = NSLock()
    private var initResults: [UInt64: InitCompletion] = [:]
    private var hostHandlers: [UInt64: HostEventChannel] = [:]
    private var pendingRequests: [RequestKey: @Sendable (RequestCompletion) -> Void] = [:]
    private var waveSubs: [SubKey: WaveSubChannel] = [:]
    private var connsSubs: [SubKey: ConnsSubChannel] = [:]
    private var monitorSubs: [SubKey: MonitorSubChannel] = [:]
    private var shutdownHandlers: [ShutdownKey: @Sendable (ShutdownCompletion) -> Void] = [:]

    // MARK: - Registration API

    func clearInitResult(token: UInt64) {
        lock.lock()
        initResults.removeValue(forKey: token)
        lock.unlock()
    }

    func takeInitResult(token: UInt64) -> InitCompletion? {
        lock.lock()
        let res = initResults.removeValue(forKey: token)
        lock.unlock()
        return res
    }

    func registerHostChannel(handle: UInt64, channel: HostEventChannel) {
        lock.lock()
        hostHandlers[handle] = channel
        lock.unlock()
    }

    func unregisterHandle(_ handle: UInt64) {
        lock.lock()
        hostHandlers.removeValue(forKey: handle)
        pendingRequests = pendingRequests.filter { $0.key.handle != handle }
        let removedWaves = waveSubs.filter { $0.key.handle == handle }.values
        let removedConns = connsSubs.filter { $0.key.handle == handle }.values
        let removedMonitors = monitorSubs.filter { $0.key.handle == handle }.values
        waveSubs = waveSubs.filter { $0.key.handle != handle }
        connsSubs = connsSubs.filter { $0.key.handle != handle }
        monitorSubs = monitorSubs.filter { $0.key.handle != handle }
        shutdownHandlers = shutdownHandlers.filter { $0.key.handle != handle }
        lock.unlock()
        for ch in removedWaves { ch.cancelConsumer() }
        for ch in removedConns { ch.cancelConsumer() }
        for ch in removedMonitors { ch.cancelConsumer() }
    }

    func registerRequest(
        handle: UInt64,
        requestId: UInt64,
        handler: @escaping @Sendable (RequestCompletion) -> Void
    ) {
        lock.lock()
        pendingRequests[RequestKey(handle: handle, requestId: requestId)] = handler
        lock.unlock()
    }

    func removeRequest(handle: UInt64, requestId: UInt64) {
        lock.lock()
        pendingRequests.removeValue(forKey: RequestKey(handle: handle, requestId: requestId))
        lock.unlock()
    }

    func registerWaveSub(handle: UInt64, subId: UInt64, channel: WaveSubChannel) {
        lock.lock()
        waveSubs[SubKey(handle: handle, subId: subId)] = channel
        lock.unlock()
    }

    func registerConnsSub(handle: UInt64, subId: UInt64, channel: ConnsSubChannel) {
        lock.lock()
        connsSubs[SubKey(handle: handle, subId: subId)] = channel
        lock.unlock()
    }

    func registerMonitorSub(handle: UInt64, subId: UInt64, channel: MonitorSubChannel) {
        lock.lock()
        monitorSubs[SubKey(handle: handle, subId: subId)] = channel
        lock.unlock()
    }

    func invalidateSub(handle: UInt64, subId: UInt64) {
        lock.lock()
        let key = SubKey(handle: handle, subId: subId)
        let w = waveSubs[key]
        let c = connsSubs[key]
        let m = monitorSubs[key]
        lock.unlock()
        w?.invalidate()
        c?.invalidate()
        m?.invalidate()
    }

    func invalidateAllStreams(handle: UInt64) {
        lock.lock()
        let waves = waveSubs.filter { $0.key.handle == handle }.values
        let conns = connsSubs.filter { $0.key.handle == handle }.values
        let monitors = monitorSubs.filter { $0.key.handle == handle }.values
        lock.unlock()
        for ch in waves { ch.invalidate() }
        for ch in conns { ch.invalidate() }
        for ch in monitors { ch.invalidate() }
    }

    func removeSub(handle: UInt64, subId: UInt64) {
        lock.lock()
        let key = SubKey(handle: handle, subId: subId)
        waveSubs.removeValue(forKey: key)
        connsSubs.removeValue(forKey: key)
        monitorSubs.removeValue(forKey: key)
        lock.unlock()
    }

    func activeSubCount(handle: UInt64) -> Int {
        lock.lock()
        let count = waveSubs.keys.filter { $0.handle == handle }.count
            + connsSubs.keys.filter { $0.handle == handle }.count
            + monitorSubs.keys.filter { $0.handle == handle }.count
        lock.unlock()
        return count
    }

    func registerShutdown(
        handle: UInt64,
        roundId: UInt64,
        handler: @escaping @Sendable (ShutdownCompletion) -> Void
    ) {
        lock.lock()
        shutdownHandlers[ShutdownKey(handle: handle, roundId: roundId)] = handler
        lock.unlock()
    }

    func removeShutdown(handle: UInt64, roundId: UInt64) {
        lock.lock()
        shutdownHandlers.removeValue(forKey: ShutdownKey(handle: handle, roundId: roundId))
        lock.unlock()
    }

    // MARK: - Internal Delivery from C Trampolines

    fileprivate func deliverInit(token: UInt64, status: Int32, handle: UInt64, data: Data) {
        lock.lock()
        initResults[token] = InitCompletion(status: status, handle: handle, payload: data)
        lock.unlock()
    }

    fileprivate func deliverHostEvent(handle: UInt64, data: Data) {
        lock.lock()
        let channel = hostHandlers[handle]
        lock.unlock()
        channel?.receive(rawData: data)
    }

    fileprivate func deliverRequest(
        handle: UInt64,
        requestId: UInt64,
        status: Int32,
        code: String,
        payload: Data
    ) {
        lock.lock()
        let handler = pendingRequests.removeValue(forKey: RequestKey(handle: handle, requestId: requestId))
        lock.unlock()
        handler?(RequestCompletion(status: status, code: code, payload: payload))
    }

    fileprivate func deliverWaveInit(handle: UInt64, subId: UInt64, status: Int32, data: Data) {
        lock.lock()
        let ch = waveSubs[SubKey(handle: handle, subId: subId)]
        lock.unlock()
        ch?.receiveInit(status: status, data: data)
    }

    fileprivate func deliverWaveTick(handle: UInt64, subId: UInt64, tick: PicoWaveTickV1) {
        lock.lock()
        let ch = waveSubs[SubKey(handle: handle, subId: subId)]
        lock.unlock()
        ch?.receiveTick(PicoWaveTick(cTick: tick))
    }

    fileprivate func deliverConnsFrame(handle: UInt64, subId: UInt64, data: Data) {
        lock.lock()
        let ch = connsSubs[SubKey(handle: handle, subId: subId)]
        lock.unlock()
        ch?.receiveFrame(data)
    }

    fileprivate func deliverMonitorInit(handle: UInt64, subId: UInt64, status: Int32, data: Data) {
        lock.lock()
        let ch = monitorSubs[SubKey(handle: handle, subId: subId)]
        lock.unlock()
        ch?.receiveInit(status: status, data: data)
    }

    fileprivate func deliverMonitorFrame(handle: UInt64, subId: UInt64, data: Data) {
        lock.lock()
        let ch = monitorSubs[SubKey(handle: handle, subId: subId)]
        lock.unlock()
        ch?.receiveFrame(data)
    }

    fileprivate func deliverStreamEnd(handle: UInt64, subId: UInt64, status: Int32, reason: String) {
        lock.lock()
        let key = SubKey(handle: handle, subId: subId)
        let w = waveSubs[key]
        let c = connsSubs[key]
        let m = monitorSubs[key]
        lock.unlock()
        w?.receiveEnd(status: status, reason: reason)
        c?.receiveEnd(status: status, reason: reason)
        m?.receiveEnd(status: status, reason: reason)
    }

    fileprivate func deliverShutdown(handle: UInt64, roundId: UInt64, status: Int32, data: Data) {
        lock.lock()
        let handler = shutdownHandlers.removeValue(forKey: ShutdownKey(handle: handle, roundId: roundId))
        lock.unlock()
        handler?(ShutdownCompletion(status: status, payload: data))
    }
}

// MARK: - Static C Function Trampolines (No Captures, Synchronous Copy Only)

@inline(__always)
private func copyCBytes(_ ptr: UnsafePointer<UInt8>?, _ len: Int) -> Data {
    guard let ptr, len > 0 else { return Data() }
    return Data(bytes: ptr, count: len)
}

@inline(__always)
private func copyCString(_ ptr: UnsafePointer<UInt8>?, _ len: Int) -> String {
    guard let ptr, len > 0 else { return "" }
    return String(decoding: UnsafeBufferPointer(start: ptr, count: len), as: UTF8.self)
}

let picoInitResultTrampoline: PicoInitResultCallback = { token, status, handle, ptr, len in
    let data = copyCBytes(ptr, len)
    FFIRouter.shared.deliverInit(token: token, status: status, handle: handle, data: data)
}

let picoHostEventTrampoline: PicoHostEventCallback = { handle, ptr, len in
    let data = copyCBytes(ptr, len)
    FFIRouter.shared.deliverHostEvent(handle: handle, data: data)
}

let picoRequestTrampoline: PicoRequestCallback = { handle, reqId, status, codePtr, codeLen, payloadPtr, payloadLen in
    let code = copyCString(codePtr, codeLen)
    let payload = copyCBytes(payloadPtr, payloadLen)
    FFIRouter.shared.deliverRequest(
        handle: handle,
        requestId: reqId,
        status: status,
        code: code,
        payload: payload
    )
}

let picoWaveInitTrampoline: PicoStreamInitCallback = { handle, subId, status, ptr, len in
    let data = copyCBytes(ptr, len)
    FFIRouter.shared.deliverWaveInit(handle: handle, subId: subId, status: status, data: data)
}

let picoWaveTickTrampoline: PicoWaveTickCallback = { handle, subId, tick in
    FFIRouter.shared.deliverWaveTick(handle: handle, subId: subId, tick: tick)
}

let picoConnsFrameTrampoline: PicoJsonStreamCallback = { handle, subId, ptr, len in
    let data = copyCBytes(ptr, len)
    FFIRouter.shared.deliverConnsFrame(handle: handle, subId: subId, data: data)
}

let picoMonitorInitTrampoline: PicoStreamInitCallback = { handle, subId, status, ptr, len in
    let data = copyCBytes(ptr, len)
    FFIRouter.shared.deliverMonitorInit(handle: handle, subId: subId, status: status, data: data)
}

let picoMonitorFrameTrampoline: PicoJsonStreamCallback = { handle, subId, ptr, len in
    let data = copyCBytes(ptr, len)
    FFIRouter.shared.deliverMonitorFrame(handle: handle, subId: subId, data: data)
}

let picoStreamEndTrampoline: PicoStreamEndCallback = { handle, subId, status, ptr, len in
    let reason = copyCString(ptr, len)
    FFIRouter.shared.deliverStreamEnd(handle: handle, subId: subId, status: status, reason: reason)
}

let picoShutdownTrampoline: PicoShutdownCallback = { handle, roundId, status, ptr, len in
    let data = copyCBytes(ptr, len)
    FFIRouter.shared.deliverShutdown(handle: handle, roundId: roundId, status: status, data: data)
}
