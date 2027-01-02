import Foundation
import Observation

/// Immutable 1-second realtime traffic rate sample in `WaveStore`.
public struct WavePoint: Sendable, Equatable, Identifiable {
    public var id: Int64 { ts }
    public let ts: Int64
    public let downRate: UInt64
    public let upRate: UInt64
    public let connected: Bool

    public init(ts: Int64, downRate: UInt64, upRate: UInt64, connected: Bool) {
        self.ts = ts
        self.downRate = downRate
        self.upRate = upRate
        self.connected = connected
    }
}

/// Dedicated `@Observable` store managing a single bounded 60-second realtime wave subscription.
/// Decoupled from `PicoAppModel` so 1 Hz wave updates only redraw wave views, never full pages.
@MainActor
@Observable
public final class WaveStore {
    public static let maxPoints = 60

    public private(set) var points: [WavePoint] = []
    public private(set) var latestTick: PicoWaveTick?
    public private(set) var isSubscribed: Bool = false
    public private(set) var isConnected: Bool = false
    public private(set) var activeSubId: UInt64?
    public private(set) var resyncCount: Int = 0
    public private(set) var lastEndReason: String?

    @ObservationIgnored private var streamTask: Task<Void, Never>?
    @ObservationIgnored private var consumerGeneration: UInt64 = 0
    @ObservationIgnored private let service: any PicoTrafficService
    @ObservationIgnored private weak var coordinator: WindowCoordinator?

    public init(service: any PicoTrafficService, coordinator: WindowCoordinator? = nil) {
        self.service = service
        self.coordinator = coordinator
    }

    public var currentDownRate: UInt64 { latestTick?.downRate ?? 0 }
    public var currentUpRate: UInt64 { latestTick?.upRate ?? 0 }
    public var activeConnections: UInt64 { latestTick?.activeConns ?? 0 }
    public var backendMode: PicoRoutingMode { latestTick?.backendMode ?? .unknown }

    public func start(includeHistory: Bool = true) {
        if isSubscribed, streamTask != nil { return }
        stop()
        consumerGeneration &+= 1
        let gen = consumerGeneration
        let expectedWinGen = coordinator?.windowGeneration ?? 0
        isSubscribed = true
        lastEndReason = nil

        streamTask = Task { @MainActor [weak self] in
            await self?.runSubscriptionLoop(
                consumerGen: gen,
                expectedWinGen: expectedWinGen,
                includeHistory: includeHistory
            )
        }
    }

    public func stop() {
        consumerGeneration &+= 1
        let task = streamTask
        streamTask = nil
        task?.cancel()

        let subToClose = activeSubId
        activeSubId = nil
        isSubscribed = false

        if let subId = subToClose {
            coordinator?.untrackStream(subId: subId)
            let svc = service
            Task {
                _ = await svc.unsubscribeStream(subId: subId)
            }
        }
    }

    /// Splits the 60s buffer into continuous line segments, breaking strictly on real second gaps
    /// (`ts[i] - ts[i-1] > 1`) or disconnected frames. Zero rates while connected stay continuous.
    public var continuousSegments: [[WavePoint]] {
        var segs: [[WavePoint]] = []
        var cur: [WavePoint] = []
        for pt in points {
            if !pt.connected {
                if !cur.isEmpty { segs.append(cur); cur = [] }
                continue
            }
            if let prev = cur.last, pt.ts - prev.ts > 1 {
                segs.append(cur)
                cur = [pt]
            } else {
                cur.append(pt)
            }
        }
        if !cur.isEmpty { segs.append(cur) }
        return segs
    }

    private func runSubscriptionLoop(
        consumerGen: UInt64,
        expectedWinGen: UInt64,
        includeHistory: Bool
    ) async {
        var needHistory = includeHistory
        while !Task.isCancelled && consumerGen == consumerGeneration {
            let sub: WaveSubscription
            do {
                sub = try await service.subscribeRealtimeWave(includeHistory: needHistory)
            } catch {
                if consumerGen == consumerGeneration {
                    isSubscribed = false
                    lastEndReason = "subscribe_failed"
                }
                return
            }

            // If stop() or window hide/close occurred while subscribing, immediately unsubscribe late subId!
            guard !Task.isCancelled, consumerGen == consumerGeneration else {
                _ = await service.unsubscribeStream(subId: sub.subId)
                return
            }
            if let coordinator, !coordinator.trackStreamIfStillActive(subId: sub.subId, expectedGeneration: expectedWinGen) {
                isSubscribed = false
                return
            }
            activeSubId = sub.subId

            var shouldResync = false
            for await event in sub.stream {
                if Task.isCancelled || consumerGen != consumerGeneration { break }
                switch event {
                case .initialized(let initPayload):
                    applyInitial(initPayload)
                case .tick(let tick):
                    applyTick(tick)
                case .resyncRequired:
                    resyncCount += 1
                    shouldResync = true
                case .ended(_, let reason):
                    lastEndReason = reason
                }
                if shouldResync { break }
            }

            // Cleanup current sub before exiting or resyncing
            let finishedSubId = sub.subId
            if activeSubId == finishedSubId {
                activeSubId = nil
            }
            coordinator?.untrackStream(subId: finishedSubId)
            _ = await service.unsubscribeStream(subId: finishedSubId)

            if shouldResync && !Task.isCancelled && consumerGen == consumerGeneration {
                needHistory = true
                continue
            }
            if consumerGen == consumerGeneration {
                isSubscribed = false
            }
            return
        }
    }

    /// Merges `.initialized` history + initial tick without allowing stale initial data to overwrite newer ticks.
    public func applyInitial(_ payload: WaveSubInit) {
        let initialTick = payload.initial.toWaveTick()
        let newestExistingTs = points.last?.ts ?? Int64.min

        // Do not let a stale initial frame overwrite newer ticks already received
        if let latest = latestTick, initialTick.ts < latest.ts {
            return
        }

        if let history = payload.history,
           history.isLengthConsistent,
           history.isTimestampsMonotonic {
            // Merge history points by second; preserve existing newer points if any
            var byTs: [Int64: WavePoint] = [:]
            byTs.reserveCapacity(Self.maxPoints)
            for pt in points {
                byTs[pt.ts] = pt
            }
            for i in 0..<history.timestamps.count {
                let ts = history.timestamps[i]
                // Never overwrite newer valid data with stale history
                if ts <= newestExistingTs, byTs[ts] != nil { continue }
                // History entries from second_ring are collected seconds (zero rate != disconnected)
                byTs[ts] = WavePoint(
                    ts: ts,
                    downRate: history.downRates[i],
                    upRate: history.upRates[i],
                    connected: true
                )
            }
            // Apply initial tick for its timestamp (latest valid value wins on same second)
            if initialTick.ts > 0 {
                byTs[initialTick.ts] = WavePoint(
                    ts: initialTick.ts,
                    downRate: initialTick.downRate,
                    upRate: initialTick.upRate,
                    connected: initialTick.connected
                )
            }
            let sorted = byTs.values.sorted { $0.ts < $1.ts }
            points = sorted.count > Self.maxPoints ? Array(sorted.suffix(Self.maxPoints)) : sorted
        } else if initialTick.ts > 0 {
            mergePoint(
                WavePoint(
                    ts: initialTick.ts,
                    downRate: initialTick.downRate,
                    upRate: initialTick.upRate,
                    connected: initialTick.connected
                )
            )
        }

        latestTick = initialTick
        isConnected = initialTick.connected
    }

    public func applyTick(_ tick: PicoWaveTick) {
        // Ignore stale ticks older than current latest
        if let latest = latestTick, tick.ts < latest.ts {
            return
        }
        latestTick = tick
        isConnected = tick.connected
        guard tick.ts > 0 else { return }
        mergePoint(
            WavePoint(
                ts: tick.ts,
                downRate: tick.downRate,
                upRate: tick.upRate,
                connected: tick.connected
            )
        )
    }

    private func mergePoint(_ pt: WavePoint) {
        if let lastIdx = points.indices.last {
            if points[lastIdx].ts == pt.ts {
                points[lastIdx] = pt
                return
            }
            if pt.ts > points[lastIdx].ts {
                points.append(pt)
                if points.count > Self.maxPoints {
                    points.removeFirst(points.count - Self.maxPoints)
                }
                return
            }
        }
        if let idx = points.firstIndex(where: { $0.ts == pt.ts }) {
            points[idx] = pt
        } else {
            points.append(pt)
            points.sort { $0.ts < $1.ts }
            if points.count > Self.maxPoints {
                points.removeFirst(points.count - Self.maxPoints)
            }
        }
    }
}
