import Foundation

public struct AppLaunchArguments: Sendable, Equatable {
    public let isScriptWorker: Bool
    public let isSilent: Bool
    public let overrideDataDir: String?
    public let isDevHost: Bool

    public init(
        isScriptWorker: Bool,
        isSilent: Bool,
        overrideDataDir: String?,
        isDevHost: Bool
    ) {
        self.isScriptWorker = isScriptWorker
        self.isSilent = isSilent
        self.overrideDataDir = overrideDataDir
        self.isDevHost = isDevHost
    }

    public static func parse(
        arguments: [String] = CommandLine.arguments,
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) -> AppLaunchArguments {
        let isScriptWorker = arguments.contains("--pico-script-worker")
        let isSilent = arguments.contains("--silent")
        var overrideDir = environment["PICO_DATA_DIR"]
        if let idx = arguments.firstIndex(of: "--data-dir"), idx + 1 < arguments.count {
            overrideDir = arguments[idx + 1]
        }
        #if DEBUG
        let isDev = true
        #else
        let isDev = environment["PICO_DEV_HOST"] == "1"
            || Bundle.main.bundleIdentifier != AppBootstrap.productionBundleID
        #endif
        return AppLaunchArguments(
            isScriptWorker: isScriptWorker,
            isSilent: isSilent,
            overrideDataDir: overrideDir,
            isDevHost: isDev
        )
    }
}

public enum BundleIntegrityError: Error, Sendable, Equatable {
    case missingGeoDirectory(path: String)
    case missingGeoFile(name: String)
    case missingCoreBinary(path: String)
    case symlinkDisallowed(path: String)
    case missingDevIsolationDir

    public func localizedMessage(language: String) -> String {
        let isEn = language == "en"
        switch self {
        case .missingGeoDirectory:
            return isEn
                ? "Bundled Geo directory (Resources/geo) is missing."
                : "应用包缺少内置 Geo 目录（Resources/geo）。"
        case .missingGeoFile(let name):
            return isEn
                ? "Bundled Geo asset '\(name)' is missing."
                : "应用包缺少内置 Geo 资源文件：\(name)。"
        case .missingCoreBinary:
            return isEn
                ? "Bundled Mihomo executable (Contents/MacOS/pico-mihomo) is missing."
                : "应用包缺少内置内核可执行文件（Contents/MacOS/pico-mihomo）。"
        case .symlinkDisallowed:
            return isEn
                ? "Bundled resource failed security check (symbolic link rejected)."
                : "应用包资源未通过安全校验（不允许符号链接）。"
        case .missingDevIsolationDir:
            return isEn
                ? "Development run requires an isolated PICO_DATA_DIR (use `make dev-isolated`)."
                : "开发运行必须提供隔离目录 PICO_DATA_DIR（请使用 `make dev-isolated`）。"
        }
    }
}

public enum AppBootstrap {
    public static let productionBundleID = "com.qzj.pico"

    /// Always resolves the production root from Application Support + fixed production Bundle ID,
    /// independent of any dev/test Bundle ID override.
    public static func productionDataRoot() -> URL {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent("Library/Application Support", isDirectory: true)
        return base.appendingPathComponent(productionBundleID, isDirectory: true)
    }

    /// Strictly resolves `Contents/Resources/geo` from the owning Bundle with ZERO fallback
    /// to current working directory or dev cache.
    public static func bundleGeoDirectory(bundle: Bundle = .main) -> URL {
        if let resURL = bundle.resourceURL {
            return resURL.appendingPathComponent("geo", isDirectory: true)
        }
        return bundle.bundleURL.appendingPathComponent("Contents/Resources/geo", isDirectory: true)
    }

    /// Strictly resolves sibling `Contents/MacOS/pico-mihomo` next to the running executable.
    public static func siblingCoreBinary(executableURL: URL? = Bundle.main.executableURL) -> URL {
        let exe = executableURL ?? URL(fileURLWithPath: CommandLine.arguments[0])
        return exe.deletingLastPathComponent().appendingPathComponent("pico-mihomo", isDirectory: false)
    }

    /// Validates bundle layout before handing off to Rust core (no CWD fallback, no symlinks).
    public static func validateBundleResources(
        bundle: Bundle = .main,
        executableURL: URL? = Bundle.main.executableURL,
        requireSiblingCore: Bool = true
    ) throws {
        let fm = FileManager.default
        let geoDir = bundleGeoDirectory(bundle: bundle)
        var isDir: ObjCBool = false
        guard fm.fileExists(atPath: geoDir.path, isDirectory: &isDir), isDir.boolValue else {
            throw BundleIntegrityError.missingGeoDirectory(path: geoDir.path)
        }
        if isSymlink(atPath: geoDir.path) {
            throw BundleIntegrityError.symlinkDisallowed(path: geoDir.path)
        }
        for fileName in ["Country.mmdb", "ASN.mmdb", "geoip.dat", "geosite.dat"] {
            let fileURL = geoDir.appendingPathComponent(fileName)
            guard fm.fileExists(atPath: fileURL.path) else {
                throw BundleIntegrityError.missingGeoFile(name: fileName)
            }
            if isSymlink(atPath: fileURL.path) {
                throw BundleIntegrityError.symlinkDisallowed(path: fileURL.path)
            }
        }
        if requireSiblingCore {
            let coreURL = siblingCoreBinary(executableURL: executableURL)
            guard fm.fileExists(atPath: coreURL.path) else {
                throw BundleIntegrityError.missingCoreBinary(path: coreURL.path)
            }
            if isSymlink(atPath: coreURL.path) {
                throw BundleIntegrityError.symlinkDisallowed(path: coreURL.path)
            }
        }
    }

    public static func makeInitConfig(
        args: AppLaunchArguments,
        bundle: Bundle = .main,
        isTest: Bool = false
    ) throws -> PicoInitConfig {
        if args.isDevHost && (args.overrideDataDir?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true) {
            throw BundleIntegrityError.missingDevIsolationDir
        }
        let geoDir = bundleGeoDirectory(bundle: bundle)
        return PicoInitConfig(
            productionRoot: productionDataRoot().path,
            overrideDataDir: args.overrideDataDir,
            bundleGeoDir: geoDir.path,
            isDevHost: args.isDevHost,
            isTest: isTest
        )
    }

    private static func isSymlink(atPath path: String) -> Bool {
        guard let attrs = try? FileManager.default.attributesOfItem(atPath: path),
              let fileType = attrs[.type] as? FileAttributeType
        else {
            return false
        }
        return fileType == .typeSymbolicLink
    }
}
