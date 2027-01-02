import Foundation

/// Captures the exact execution context of an in-flight read query so late responses,
/// errors, or loading-state completions can never overwrite newer UI state.
public struct QueryToken: Sendable, Equatable {
    public let channel: String
    public let requestSeq: UInt64
    public let windowGeneration: UInt64
    public let pageActivationSeq: UInt64
    public let privacyGeneration: UInt64
    public let queryFingerprint: String

    public init(
        channel: String,
        requestSeq: UInt64,
        windowGeneration: UInt64,
        pageActivationSeq: UInt64,
        privacyGeneration: UInt64,
        queryFingerprint: String
    ) {
        self.channel = channel
        self.requestSeq = requestSeq
        self.windowGeneration = windowGeneration
        self.pageActivationSeq = pageActivationSeq
        self.privacyGeneration = privacyGeneration
        self.queryFingerprint = queryFingerprint
    }
}

/// `@MainActor` registry managing independent cancellable request channels (e.g. main query,
/// per-dimension paging, drilldowns, bucket inspect, entity inspector, audit list & details).
/// Guarantees: invalidate sequence FIRST, then cancel old task; validate full token on commit.
@MainActor
public final class RequestChannelPool {
    private struct ChannelState {
        var seq: UInt64 = 0
        var task: Task<Void, Never>?
        var activeFingerprint: String = ""
    }

    private var channels: [String: ChannelState] = [:]

    public init() {}

    /// Issues a fresh `QueryToken` for `channel`, invalidating and cancelling any prior task on that channel.
    @discardableResult
    public func begin(
        channel: String,
        windowGeneration: UInt64,
        pageActivationSeq: UInt64,
        privacyGeneration: UInt64,
        fingerprint: String
    ) -> QueryToken {
        var state = channels[channel] ?? ChannelState()
        state.seq &+= 1
        let oldTask = state.task
        state.task = nil
        state.activeFingerprint = fingerprint
        channels[channel] = state
        oldTask?.cancel()

        return QueryToken(
            channel: channel,
            requestSeq: state.seq,
            windowGeneration: windowGeneration,
            pageActivationSeq: pageActivationSeq,
            privacyGeneration: privacyGeneration,
            queryFingerprint: fingerprint
        )
    }

    public func attach(task: Task<Void, Never>, to token: QueryToken) {
        guard var state = channels[token.channel], state.seq == token.requestSeq else {
            task.cancel()
            return
        }
        state.task = task
        channels[token.channel] = state
    }

    /// Returns true ONLY when the channel sequence, fingerprint, window generation,
    /// page activation, privacy generation, and visibility all still match.
    public func isValid(
        _ token: QueryToken,
        windowGeneration: UInt64,
        pageActivationSeq: UInt64,
        privacyGeneration: UInt64,
        isVisible: Bool = true
    ) -> Bool {
        guard isVisible,
              let state = channels[token.channel],
              state.seq == token.requestSeq,
              state.activeFingerprint == token.queryFingerprint,
              token.windowGeneration == windowGeneration,
              token.pageActivationSeq == pageActivationSeq,
              token.privacyGeneration == privacyGeneration
        else {
            return false
        }
        return true
    }

    /// Invalidates sequence first, then cancels the task on a single channel.
    public func cancel(channel: String) {
        guard var state = channels[channel] else { return }
        state.seq &+= 1
        let task = state.task
        state.task = nil
        state.activeFingerprint = ""
        channels[channel] = state
        task?.cancel()
    }

    /// Invalidates and cancels every channel whose key starts with `prefix`.
    public func cancel(prefix: String) {
        for key in Array(channels.keys) where key.hasPrefix(prefix) {
            cancel(channel: key)
        }
    }

    /// Invalidates and cancels all channels (e.g. on page leave, hide, close, or privacy toggle).
    public func cancelAll() {
        for key in Array(channels.keys) {
            cancel(channel: key)
        }
    }

    public func activeTaskCount() -> Int {
        channels.values.reduce(0) { $0 + ($1.task != nil ? 1 : 0) }
    }

    public func markCompleted(_ token: QueryToken) {
        guard var state = channels[token.channel], state.seq == token.requestSeq else { return }
        state.task = nil
        channels[token.channel] = state
    }
}
