import AppKit
import SwiftUI

/// SwiftUI view for safely loading cached app icons via `AppIconLoader`.
/// Never touches disk when `privacyMode == true`, and drops late results after row reuse,
/// `cacheEpoch` bump, or `privacyGeneration` bump.
public struct AppIconView: View {
    public let rowIdentity: String
    public let cacheKey: String?
    public let bundlePath: String?
    public let iconsDirectory: URL
    public let loader: AppIconLoader
    public let privacyMode: Bool
    public let size: CGFloat

    @State private var loadedImage: NSImage?
    @State private var loadedSignature: String = ""

    public init(
        rowIdentity: String,
        cacheKey: String?,
        bundlePath: String? = nil,
        iconsDirectory: URL,
        loader: AppIconLoader,
        privacyMode: Bool,
        size: CGFloat = 18
    ) {
        self.rowIdentity = rowIdentity
        self.cacheKey = cacheKey
        self.bundlePath = bundlePath
        self.iconsDirectory = iconsDirectory
        self.loader = loader
        self.privacyMode = privacyMode
        self.size = size
    }

    private var requestSignature: String {
        "\(rowIdentity)|\(cacheKey ?? "")|\(bundlePath ?? "")|\(privacyMode)|\(loader.cacheEpoch)|\(loader.privacyGeneration)"
    }

    public var body: some View {
        Group {
            if !privacyMode, let img = displayedImage {
                Image(nsImage: img)
                    .resizable()
                    .interpolation(.high)
                    .scaledToFit()
            } else {
                Image(systemName: privacyMode ? "eye.slash" : "app.fill")
                    .resizable()
                    .scaledToFit()
                    .foregroundStyle(.secondary)
                    .padding(2)
            }
        }
        .frame(width: size, height: size)
        .clipShape(RoundedRectangle(cornerRadius: max(3, size * 0.22)))
        .task(id: requestSignature) {
            await loadIfNeeded()
        }
    }

    private var displayedImage: NSImage? {
        guard !privacyMode else { return nil }
        if loadedSignature == requestSignature, let img = loadedImage {
            return img
        }
        if let key = cacheKey, let cached = loader.cachedIcon(cacheKey: key, privacyMode: false) {
            return cached
        }
        return nil
    }

    private func loadIfNeeded() async {
        let sig = requestSignature
        guard !privacyMode else {
            loadedImage = nil
            loadedSignature = sig
            return
        }
        if let key = cacheKey {
            let img = await loader.loadIcon(cacheKey: key, iconsDirectory: iconsDirectory, privacyMode: false)
            guard !Task.isCancelled, sig == requestSignature else { return }
            if let img {
                loadedImage = img
                loadedSignature = sig
                return
            }
        }
        if let path = bundlePath,
           let bundleImg = loader.iconForTrustedAppBundle(path: path, privacyMode: false) {
            guard !Task.isCancelled, sig == requestSignature else { return }
            loadedImage = bundleImg
            loadedSignature = sig
            return
        }
        loadedImage = nil
        loadedSignature = sig
    }
}
