import AppKit
import Foundation
import UniformTypeIdentifiers

/// Native icon loader backed by `NSCache`, invalidated on core `IconCacheInvalidated` and privacy toggles.
@MainActor
public final class AppIconLoader {
    private let cache = NSCache<NSString, NSImage>()
    public private(set) var cacheEpoch: UInt64 = 0
    public private(set) var privacyGeneration: UInt64 = 0

    public init() {
        cache.countLimit = 256
    }

    public func invalidateForCoreEpoch(_ epoch: UInt64) {
        if epoch != cacheEpoch {
            cacheEpoch = epoch
            cache.removeAllObjects()
        }
    }

    public func invalidateForPrivacyToggle() {
        privacyGeneration += 1
        cache.removeAllObjects()
    }

    public func icon(cacheKey: String?, iconsDirectory: URL, privacyMode: Bool) -> NSImage? {
        guard !privacyMode, let cacheKey, !cacheKey.isEmpty else { return nil }
        // Guard against path traversal in cache key
        guard !cacheKey.contains("/"), !cacheKey.contains(".."), !cacheKey.contains("\0") else {
            return nil
        }
        let fullKey = "\(cacheEpoch):\(privacyGeneration):\(cacheKey)" as NSString
        if let cached = cache.object(forKey: fullKey) {
            return cached
        }
        let pngURL = iconsDirectory.appendingPathComponent("\(cacheKey).png")
        guard FileManager.default.fileExists(atPath: pngURL.path),
              let img = NSImage(contentsOf: pngURL)
        else {
            return nil
        }
        cache.setObject(img, forKey: fullKey)
        return img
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

/// Shell coordinator owning `open_data_dir`, `NSOpenPanel` local imports, and `AppIconLoader`.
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
}
