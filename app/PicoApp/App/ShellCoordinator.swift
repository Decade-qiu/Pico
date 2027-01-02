import AppKit
import Foundation
import UniformTypeIdentifiers

/// Native icon loader backed by `NSCache` (limit 256), invalidated on core `IconCacheInvalidated`
/// and privacy toggles. Resolves core icon filenames safely without double `.png` suffixes,
/// rejects path traversal and symlink escapes outside `iconsDirectory`, and coalesces async loads.
@MainActor
public final class AppIconLoader {
    private let cache = NSCache<NSString, NSImage>()
    private var inFlightTasks: [String: Task<NSImage?, Never>] = [:]
    public private(set) var cacheEpoch: UInt64 = 0
    public private(set) var privacyGeneration: UInt64 = 0

    public init() {
        cache.countLimit = 256
    }

    public func invalidateForCoreEpoch(_ epoch: UInt64) {
        if epoch != cacheEpoch {
            cacheEpoch = epoch
            cancelAllInFlight()
            cache.removeAllObjects()
        }
    }

    public func invalidateForPrivacyToggle() {
        privacyGeneration &+= 1
        cancelAllInFlight()
        cache.removeAllObjects()
    }

    private func cancelAllInFlight() {
        for (_, task) in inFlightTasks {
            task.cancel()
        }
        inFlightTasks.removeAll()
    }

    /// Validates a core-provided `iconCache` filename (which already ends with `.png` in `app_resolver.rs`,
    /// e.g. `v2_0123456789abcdef.png`) and returns a safe file URL strictly inside `iconsDirectory`.
    public nonisolated static func resolvedSafeIconURL(cacheKey: String?, iconsDirectory: URL) -> URL? {
        guard let raw = cacheKey?.trimmingCharacters(in: .whitespacesAndNewlines),
              !raw.isEmpty,
              !raw.contains("/"),
              !raw.contains("\\"),
              !raw.contains(".."),
              !raw.contains("\0"),
              raw != "."
        else {
            return nil
        }

        // Core `app_resolver.rs` returns `v2_<hex>.png`; resolve once so `.png.png` never occurs.
        let fileName = raw.lowercased().hasSuffix(".png") ? raw : "\(raw).png"
        let canonicalDir = iconsDirectory.standardizedFileURL.resolvingSymlinksInPath()
        let candidate = canonicalDir.appendingPathComponent(fileName, isDirectory: false)

        // Reject symlinks or escapes pointing outside canonicalDir.
        let fm = FileManager.default
        guard fm.fileExists(atPath: candidate.path) else {
            return nil
        }
        if let attrs = try? fm.attributesOfItem(atPath: candidate.path),
           let ftype = attrs[.type] as? FileAttributeType,
           ftype == .typeSymbolicLink {
            let resolvedTarget = candidate.resolvingSymlinksInPath().path
            let dirPrefix = canonicalDir.path.hasSuffix("/") ? canonicalDir.path : canonicalDir.path + "/"
            guard resolvedTarget.hasPrefix(dirPrefix) else {
                return nil
            }
        }

        let resolvedCandidate = candidate.standardizedFileURL.resolvingSymlinksInPath()
        let dirPrefix = canonicalDir.path.hasSuffix("/") ? canonicalDir.path : canonicalDir.path + "/"
        guard resolvedCandidate.path.hasPrefix(dirPrefix) else {
            return nil
        }
        return resolvedCandidate
    }

    /// Fast cache-only lookup on `@MainActor` (zero disk I/O).
    public func cachedIcon(cacheKey: String?, privacyMode: Bool) -> NSImage? {
        guard !privacyMode, let cacheKey, !cacheKey.isEmpty else { return nil }
        let fullKey = "\(cacheEpoch):\(privacyGeneration):\(cacheKey)" as NSString
        return cache.object(forKey: fullKey)
    }

    /// Synchronous convenience lookup (used by existing unit tests); checks safe path and cache.
    public func icon(cacheKey: String?, iconsDirectory: URL, privacyMode: Bool) -> NSImage? {
        guard !privacyMode, let cacheKey, !cacheKey.isEmpty else { return nil }
        let fullKey = "\(cacheEpoch):\(privacyGeneration):\(cacheKey)" as NSString
        if let cached = cache.object(forKey: fullKey) {
            return cached
        }
        guard let safeURL = Self.resolvedSafeIconURL(cacheKey: cacheKey, iconsDirectory: iconsDirectory),
              let img = NSImage(contentsOf: safeURL)
        else {
            return nil
        }
        cache.setObject(img, forKey: fullKey)
        return img
    }

    /// Async coalesced icon loader running disk decode off `@MainActor`.
    /// Validates `(cacheEpoch, privacyGeneration)` after load so late results after a privacy toggle
    /// or cache invalidation are dropped and never cached or returned.
    public func loadIcon(
        cacheKey: String?,
        iconsDirectory: URL,
        privacyMode: Bool,
        fileReader: (@Sendable (URL) async -> Data?)? = nil
    ) async -> NSImage? {
        guard !privacyMode, let cacheKey, !cacheKey.isEmpty else { return nil }
        let expectedEpoch = cacheEpoch
        let expectedPrivacyGen = privacyGeneration
        let fullKeyStr = "\(expectedEpoch):\(expectedPrivacyGen):\(cacheKey)"
        let fullKey = fullKeyStr as NSString

        if let cached = cache.object(forKey: fullKey) {
            return cached
        }

        if let existing = inFlightTasks[fullKeyStr] {
            let result = await existing.value
            guard !Task.isCancelled,
                  expectedEpoch == cacheEpoch,
                  expectedPrivacyGen == privacyGeneration
            else {
                return nil
            }
            return result
        }

        let dirCopy = iconsDirectory
        let keyCopy = cacheKey
        let task = Task<NSImage?, Never> {
            let data: Data?
            if let customReader = fileReader {
                guard let safeURL = AppIconLoader.resolvedSafeIconURL(cacheKey: keyCopy, iconsDirectory: dirCopy) else {
                    return nil
                }
                data = await customReader(safeURL)
            } else {
                data = await Task.detached(priority: .utility) {
                    guard let safeURL = AppIconLoader.resolvedSafeIconURL(cacheKey: keyCopy, iconsDirectory: dirCopy) else {
                        return nil
                    }
                    return try? Data(contentsOf: safeURL, options: [.mappedIfSafe])
                }.value
            }
            guard !Task.isCancelled, let data else { return nil }
            return NSImage(data: data)
        }

        inFlightTasks[fullKeyStr] = task
        let image = await task.value
        inFlightTasks.removeValue(forKey: fullKeyStr)

        guard !Task.isCancelled,
              expectedEpoch == cacheEpoch,
              expectedPrivacyGen == privacyGeneration
        else {
            return nil
        }

        if let image {
            cache.setObject(image, forKey: fullKey)
        }
        return image
    }

    public func iconForTrustedAppBundle(path: String, privacyMode: Bool) -> NSImage? {
        guard !privacyMode, path.hasPrefix("/"), FileManager.default.fileExists(atPath: path) else {
            return nil
        }
        let fullKey = "app:\(cacheEpoch):\(privacyGeneration):\(path)" as NSString
        if let cached = cache.object(forKey: fullKey) {
            return cached
        }
        let img = NSWorkspace.shared.icon(forFile: path)
        cache.setObject(img, forKey: fullKey)
        return img
    }
}

/// Shell coordinator owning `open_data_dir`, `NSOpenPanel` local imports, `NSSavePanel` exports, and `AppIconLoader`.
@MainActor
public final class ShellCoordinator {
    public let iconLoader = AppIconLoader()

    public init() {}

    /// Shell capability `open_data_dir`: reveals the core-confirmed actual data directory in Finder.
    @discardableResult
    public func openDataDirectory(at confirmedDataRoot: String) -> Bool {
        let trimmed = confirmedDataRoot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.hasPrefix("/") else { return false }
        let url = URL(fileURLWithPath: trimmed, isDirectory: true)
        var isDir: ObjCBool = false
        guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir), isDir.boolValue else {
            return false
        }
        return NSWorkspace.shared.open(url)
    }

    /// Presents `NSOpenPanel` for local YAML profile selection without holding any core locks.
    /// Returns `nil` on user cancel (zero writes triggered).
    public func pickLocalYAMLFile(title: String, attachedTo window: NSWindow?) async -> URL? {
        let panel = NSOpenPanel()
        panel.title = title
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        panel.canChooseFiles = true
        panel.resolvesAliases = false
        var types: [UTType] = []
        if let yaml = UTType(filenameExtension: "yaml") { types.append(yaml) }
        if let yml = UTType(filenameExtension: "yml") { types.append(yml) }
        if types.isEmpty { types = [.plainText] }
        panel.allowedContentTypes = types

        if let window {
            let response = await panel.beginSheetModal(for: window)
            return response == .OK ? panel.url : nil
        } else {
            let response = panel.runModal()
            return response == .OK ? panel.url : nil
        }
    }

    /// Presents `NSSavePanel` for exporting frozen CSV / Markdown / JSON summaries.
    /// Returns `nil` when cancelled (writes nothing to disk).
    public func pickExportDestination(
        title: String,
        suggestedFileName: String,
        contentType: UTType,
        attachedTo window: NSWindow?
    ) async -> URL? {
        let panel = NSSavePanel()
        panel.title = title
        panel.nameFieldStringValue = suggestedFileName
        panel.allowedContentTypes = [contentType]
        panel.canCreateDirectories = true

        if let window {
            let response = await panel.beginSheetModal(for: window)
            return response == .OK ? panel.url : nil
        } else {
            let response = panel.runModal()
            return response == .OK ? panel.url : nil
        }
    }
}
