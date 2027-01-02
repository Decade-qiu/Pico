import CPicoFFI
import Foundation

public enum PicoFFIError: Error, Sendable, Equatable {
    case abiMismatch(expected: UInt32, actual: UInt32)
    case invalidArg(code: String)
    case invalidHandle
    case alreadyInitialized
    case instanceBusy
    case useDevIsolated
    case unsafeDataDir
    case shuttingDown
    case notStarted
    case shutdownRequired
    case cancelled
    case timeout(operation: String)
    case hidden
    case stale
    case internalPanic(code: String)
    case decodeFailed(operation: String)
    case business(code: String)
    case runtime(code: String)

    public static func from(status rawStatus: Int32, code: String) -> PicoFFIError {
        let normalizedCode = code.isEmpty ? "unknown_error" : code
        switch rawStatus {
        case Int32(PICO_STATUS_INVALID_ARG.rawValue):
            return .invalidArg(code: normalizedCode)
        case Int32(PICO_STATUS_INVALID_HANDLE.rawValue):
            return .invalidHandle
        case Int32(PICO_STATUS_ALREADY_INITIALIZED.rawValue):
            return .alreadyInitialized
        case Int32(PICO_STATUS_INSTANCE_BUSY.rawValue):
            return .instanceBusy
        case Int32(PICO_STATUS_USE_DEV_ISOLATED.rawValue):
            return .useDevIsolated
        case Int32(PICO_STATUS_UNSAFE_DATA_DIR.rawValue):
            return .unsafeDataDir
        case Int32(PICO_STATUS_SHUTTING_DOWN.rawValue):
            return .shuttingDown
        case Int32(PICO_STATUS_NOT_STARTED.rawValue):
            return .notStarted
        case Int32(PICO_STATUS_SHUTDOWN_REQUIRED.rawValue):
            return .shutdownRequired
        case Int32(PICO_STATUS_CANCELLED.rawValue):
            return .cancelled
        case Int32(PICO_STATUS_INTERNAL_PANIC.rawValue):
            return .internalPanic(code: normalizedCode)
        case Int32(PICO_STATUS_HIDDEN.rawValue):
            return .hidden
        case Int32(PICO_STATUS_STALE.rawValue):
            return .stale
        case Int32(PICO_STATUS_ABI_MISMATCH.rawValue):
            return .abiMismatch(expected: UInt32(PICO_ABI_VERSION_V1), actual: 0)
        case Int32(PICO_STATUS_RUNTIME_ERROR.rawValue):
            return .runtime(code: normalizedCode)
        default:
            return .business(code: normalizedCode)
        }
    }

    public var errorCode: String {
        switch self {
        case .abiMismatch: return "abi_mismatch"
        case .invalidArg(let c): return c
        case .invalidHandle: return "invalid_handle"
        case .alreadyInitialized: return "already_initialized"
        case .instanceBusy: return "instance_busy"
        case .useDevIsolated: return "use_make_dev_isolated"
        case .unsafeDataDir: return "unsafe_data_directory"
        case .shuttingDown: return "shutting_down"
        case .notStarted: return "not_started"
        case .shutdownRequired: return "shutdown_required"
        case .cancelled: return "cancelled"
        case .timeout: return "timeout"
        case .hidden: return "hidden"
        case .stale: return "stale"
        case .internalPanic(let c): return c
        case .decodeFailed: return "decode_failed"
        case .business(let c): return c
        case .runtime(let c): return c
        }
    }

    /// Bilingual user-facing description without ever exposing secrets, URLs, or raw configs.
    public func localizedMessage(language: String, privacyMode: Bool = false) -> String {
        let isEn = language == "en"
        switch self {
        case .abiMismatch(let expected, let actual):
            return isEn
                ? "Core library ABI mismatch (expected v\(expected), got v\(actual)). Please reinstall Pico."
                : "核心库 ABI 版本不匹配（期望 v\(expected)，实际 v\(actual)），请重新安装 Pico。"
        case .instanceBusy:
            return isEn
                ? "Another Pico instance is already using this data directory."
                : "另一个 Pico 实例正在使用此数据目录。"
        case .useDevIsolated:
            return isEn
                ? "Development builds must run via `make dev-isolated` with an isolated PICO_DATA_DIR."
                : "开发版本必须通过 `make dev-isolated` 在隔离数据目录中启动。"
        case .unsafeDataDir:
            return isEn
                ? "Data directory failed safety checks (must be a non-symlink absolute directory)."
                : "数据目录未通过安全校验（必须为非符号链接的绝对目录）。"
        case .shuttingDown:
            return isEn ? "Pico is shutting down." : "Pico 正在退出。"
        case .cancelled:
            return isEn ? "Operation cancelled." : "操作已取消。"
        case .timeout:
            return isEn ? "Operation timed out. Still checking core state." : "操作超时，正在重新检查核心状态。"
        case .stale:
            return isEn ? "State changed concurrently; please refresh and retry." : "状态已发生变化，请刷新后重试。"
        case .hidden:
            return isEn ? "Main window is hidden; foreground action skipped." : "主窗口不可见，已跳过前台采样操作。"
        case .internalPanic:
            return isEn ? "Internal core error recovered safely. Please inspect core status." : "核心发生内部异常并已安全隔离，请检查核心状态。"
        case .business(let code):
            if privacyMode {
                return isEn ? "Operation failed (\(sanitizedShortCode(code)))." : "操作失败（\(sanitizedShortCode(code))）。"
            }
            return localizedBusinessCode(code, isEn: isEn)
        case .invalidArg(let code):
            return isEn ? "Invalid input (\(sanitizedShortCode(code)))." : "无效参数（\(sanitizedShortCode(code))）。"
        case .invalidHandle:
            return isEn ? "Core session is no longer active." : "核心会话已失效。"
        case .alreadyInitialized:
            return isEn ? "Core is already initialized." : "核心已初始化。"
        case .notStarted:
            return isEn ? "Core background runtime has not started." : "核心后台尚未启动。"
        case .shutdownRequired:
            return isEn ? "Graceful shutdown must complete before destroying core." : "必须先完成优雅关停再销毁核心。"
        case .decodeFailed:
            return isEn ? "Failed to decode core response." : "核心响应解码失败。"
        case .runtime(let code):
            return isEn ? "Runtime error (\(sanitizedShortCode(code)))." : "运行时错误（\(sanitizedShortCode(code))）。"
        }
    }

    private func sanitizedShortCode(_ raw: String) -> String {
        let token = raw.split(separator: ":").first.map(String.init) ?? raw
        let filtered = token.filter { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "_" || $0 == "-") }
        return filtered.isEmpty ? "error" : String(filtered.prefix(48))
    }

    private func localizedBusinessCode(_ code: String, isEn: Bool) -> String {
        switch code {
        case "external_offline":
            return isEn ? "External Mihomo controller is unreachable." : "无法连接到外部 Mihomo 控制器。"
        case "yaml", "invalid_yaml":
            return isEn ? "Invalid YAML configuration file." : "配置文件 YAML 格式无效。"
        case "too_large":
            return isEn ? "Configuration file exceeds the 8 MiB limit." : "配置文件超过 8 MiB 大小限制。"
        case "unsafe_path":
            return isEn ? "File path failed safety validation." : "文件路径未通过安全校验。"
        case "missing_file":
            return isEn ? "Selected file could not be read." : "无法读取所选文件。"
        case "geo_missing", "geo":
            return isEn ? "Bundled Geo database is missing or invalid." : "内置 Geo 数据库缺失或校验失败。"
        case "pac_confirmation_required":
            return isEn ? "Existing PAC configuration requires confirmation before takeover." : "检测到已有 PAC 配置，接管前需要确认。"
        case "sysproxy_restore_failed":
            return isEn ? "Failed to restore system proxy; please repair before quitting." : "系统代理恢复失败，请在退出前完成修复。"
        case "tun_release_failed":
            return isEn ? "Failed to release TUN session; inspect core status before quitting." : "TUN 会话释放失败，请检查核心状态后重试。"
        default:
            return isEn ? "Core error: \(sanitizedShortCode(code))" : "核心错误：\(sanitizedShortCode(code))"
        }
    }
}
