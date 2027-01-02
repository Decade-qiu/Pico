import Foundation

/// Runtime bilingual (`zh` / `en`) string lookup combining M1 shell keys and the full
/// compiled 1,163-pair application catalog (`PicoLocalizationCatalog`), plus named `{param}` interpolation.
public struct PicoStrings: Sendable {
    public let language: String
    public var isEn: Bool { language == "en" }

    public init(language: String) {
        self.language = language == "en" ? "en" : "zh"
    }

    public func t(_ key: String) -> String {
        if isEn {
            return Self.en[key] ?? Self.zh[key] ?? key
        } else {
            return Self.zh[key] ?? Self.en[key] ?? key
        }
    }

    /// Replaces named placeholders `{name}` by exact parameter name without relying on positional order.
    public func t(_ key: String, _ params: [String: String]) -> String {
        var template = t(key)
        for (name, value) in params {
            template = template.replacingOccurrences(of: "{\(name)}", with: value)
        }
        return template
    }

    /// Privacy-aware formatting for addresses, ports, and diagnostics.
    public func formatHostPort(_ port: UInt16?, privacyMode: Bool) -> String {
        guard let port else { return isEn ? "Not listening" : "未监听" }
        return privacyMode ? "127.0.0.1:****" : "127.0.0.1:\(port)"
    }

    public func redactPath(_ path: String, privacyMode: Bool) -> String {
        guard privacyMode else { return path }
        let last = URL(fileURLWithPath: path).lastPathComponent
        return "…/\(last.isEmpty ? "data" : last)"
    }

    public func redactAppName(_ name: String, ordinal: Int, privacyMode: Bool) -> String {
        guard privacyMode else { return name }
        let ord = String(format: "%02d", max(1, ordinal))
        return isEn ? "App \(ord)" : "应用 \(ord)"
    }

    /// Extracts sorted unique `{placeholder}` names from a localized template string.
    public static func placeholderNames(in template: String) -> Set<String> {
        var names = Set<String>()
        var idx = template.startIndex
        while idx < template.endIndex {
            if template[idx] == "{" {
                let start = template.index(after: idx)
                if let end = template[start...].firstIndex(of: "}") {
                    let token = String(template[start..<end])
                    if !token.isEmpty, token.allSatisfy({ $0.isLetter || $0.isNumber || $0 == "_" }) {
                        names.insert(token)
                    }
                    idx = template.index(after: end)
                    continue
                }
            }
            idx = template.index(after: idx)
        }
        return names
    }

    // M1/M2 native shell keys (kept separate from PicoLocalizationCatalog to verify zero unintended collisions)
    public static let shellZh: [String: String] = [
        "app.title": "Pico · 原生核心控制台",
        "badge.simulated": "隔离模拟模式（不修改真实系统配置）",
        "badge.production": "正式运行模式",
        "badge.privacy": "隐私模式已开启",
        "section.core": "核心状态",
        "section.sysproxy": "系统代理与 TUN",
        "section.actions": "快速操作",
        "section.diagnostics": "启动与运行诊断",
        "section.appearance": "语言、外观与隐私",
        "section.loginItem": "登录启动",
        "label.source": "核心来源",
        "label.version": "内核版本",
        "label.port": "代理端口",
        "label.generation": "核心代次 / 序号",
        "label.dataRoot": "数据目录",
        "label.stats": "流量统计",
        "label.statsOnline": "正常采集",
        "label.statsOffline": "统计离线（仅转发可用）",
        "label.tun": "TUN 服务",
        "label.sysproxy": "系统代理状态",
        "label.mode": "路由模式",
        "action.importLocal": "导入本地 YAML 配置…",
        "action.activateDraft": "激活已导入配置",
        "action.enableSysproxy": "启用系统代理",
        "action.disableSysproxy": "关闭系统代理",
        "action.restoreSysproxy": "重试恢复系统代理",
        "action.forceRestoreOriginal": "强制恢复原代理设置",
        "action.keepExternalProxy": "保留当前外部代理设置",
        "action.cancelPac": "取消 PAC 接管确认",
        "action.confirmPac": "确认接管并关闭现有 PAC",
        "action.refresh": "刷新状态",
        "action.openDataDir": "在 Finder 中打开数据目录",
        "action.restartCore": "重启 Mihomo 内核",
        "action.testExternal": "测试外部控制器",
        "action.connectExternal": "连接外部控制器",
        "action.pause": "暂停流量采集",
        "action.resume": "恢复流量采集",
        "action.about": "关于 Pico",
        "action.restartApp": "重启 Pico",
        "action.quitApp": "退出 Pico",
        "menu.openMain": "打开主界面",
        "menu.openProxies": "代理与节点",
        "menu.openSystem": "系统监控",
        "menu.openRepair": "核心状态与修复",
        "menu.modeRule": "规则模式 (Rule)",
        "menu.modeDirect": "直连模式 (Direct)",
        "menu.modeGlobal": "全局模式 (Global)",
        "menu.pause": "暂停采集",
        "menu.resume": "恢复采集",
        "menu.about": "关于 Pico",
        "menu.restart": "重启 Pico",
        "menu.quit": "退出 Pico",
        "warning.shutdownVeto": "退出已中止：请先修复系统代理或 TUN 状态后重试。",
        "warning.ambiguousRecovery": "检测到系统代理在退出或异常恢复期间被外部修改，请选择恢复原代理设置或保留当前外部设置。",
        "warning.pacConfirm": "检测到系统当前存在 PAC 配置，继续将临时接管并在退出时恢复。",
        "warning.slowWrite": "仍在处理配置变更，请稍候…",
        "warning.unconfigured": "尚未配置 Mihomo 源。请导入本地 YAML 配置或连接外部控制器（不会自动开启系统代理或 TUN）。",
        "appearance.system": "跟随系统",
        "appearance.light": "浅色",
        "appearance.dark": "深色",
        "privacy.toggle": "隐私模式",
        "privacy.externalRedacted": "隐私模式下已隐藏外部控制器地址与密钥输入。",
        "language.zh": "中文",
        "language.en": "English",
        "about.body": "Pico 原生 macOS 控制台。共享独立 Rust 核心引擎，支持 Apple Silicon 与 Intel 双架构。",
        "loginItem.simulated": "隔离环境下登录启动已切换为模拟状态（不写入 LaunchAgents）。",
        "loginItem.enabled": "登录时静默启动 (--silent)",
        "status.noDiagnostics": "暂无异常诊断日志。",
    ]

    public static let shellEn: [String: String] = [
        "app.title": "Pico · Native Core Console",
        "badge.simulated": "Isolated Simulation Mode (Zero Real OS Writes)",
        "badge.production": "Production Mode",
        "badge.privacy": "Privacy Mode Active",
        "section.core": "Core Status",
        "section.sysproxy": "System Proxy & TUN",
        "section.actions": "Actions",
        "section.diagnostics": "Startup & Runtime Diagnostics",
        "section.appearance": "Language, Appearance & Privacy",
        "section.loginItem": "Launch at Login",
        "label.source": "Core Source",
        "label.version": "Mihomo Version",
        "label.port": "Proxy Port",
        "label.generation": "Generation / Seq",
        "label.dataRoot": "Data Directory",
        "label.stats": "Statistics",
        "label.statsOnline": "Active",
        "label.statsOffline": "Statistics Offline (Forwarding Only)",
        "label.tun": "TUN Service",
        "label.sysproxy": "System Proxy",
        "label.mode": "Routing Mode",
        "action.importLocal": "Import Local YAML…",
        "action.activateDraft": "Activate Imported Draft",
        "action.enableSysproxy": "Enable System Proxy",
        "action.disableSysproxy": "Disable System Proxy",
        "action.restoreSysproxy": "Retry System Proxy Restore",
        "action.forceRestoreOriginal": "Force Restore Original Proxy",
        "action.keepExternalProxy": "Keep Current External Proxy",
        "action.cancelPac": "Cancel PAC Confirmation",
        "action.confirmPac": "Confirm Takeover Over Existing PAC",
        "action.refresh": "Refresh Status",
        "action.openDataDir": "Open Data Directory in Finder",
        "action.restartCore": "Restart Mihomo Core",
        "action.testExternal": "Test External Controller",
        "action.connectExternal": "Connect External Controller",
        "action.pause": "Pause Collection",
        "action.resume": "Resume Collection",
        "action.about": "About Pico",
        "action.restartApp": "Restart Pico",
        "action.quitApp": "Quit Pico",
        "menu.openMain": "Open Main Window",
        "menu.openProxies": "Proxies",
        "menu.openSystem": "System Monitor",
        "menu.openRepair": "Core Status & Repair",
        "menu.modeRule": "Rule Mode",
        "menu.modeDirect": "Direct Mode",
        "menu.modeGlobal": "Global Mode",
        "menu.pause": "Pause Collection",
        "menu.resume": "Resume Collection",
        "menu.about": "About Pico",
        "menu.restart": "Restart Pico",
        "menu.quit": "Quit Pico",
        "warning.shutdownVeto": "Quit paused: restore System Proxy or TUN state before retrying.",
        "warning.ambiguousRecovery": "System proxy settings were modified externally during recovery. Choose whether to restore the original settings or keep the external configuration.",
        "warning.pacConfirm": "Existing PAC configuration detected. Confirm before takeover (restored on quit).",
        "warning.slowWrite": "Still applying configuration changes…",
        "warning.unconfigured": "No Mihomo source configured yet. Import a local YAML profile or connect an external controller (System Proxy and TUN remain off by default).",
        "appearance.system": "System",
        "appearance.light": "Light",
        "appearance.dark": "Dark",
        "privacy.toggle": "Privacy Mode",
        "privacy.externalRedacted": "External controller URL and secret inputs are hidden in Privacy Mode.",
        "language.zh": "中文",
        "language.en": "English",
        "about.body": "Pico native macOS console, powered in-process by the shared Rust core for Apple Silicon and Intel.",
        "loginItem.simulated": "Launch at login is simulated in isolated mode (no LaunchAgent registration).",
        "loginItem.enabled": "Launch silently at login (--silent)",
        "status.noDiagnostics": "No diagnostic warnings recorded.",
    ]

    public static let zh: [String: String] = {
        var merged: [String: String] = [:]
        merged.reserveCapacity(1250)
        for mod in PicoLocalizationCatalog.modules {
            for entry in mod.entries {
                merged[entry.key] = entry.zh
            }
        }
        for (k, v) in shellZh {
            merged[k] = v
        }
        return merged
    }()

    public static let en: [String: String] = {
        var merged: [String: String] = [:]
        merged.reserveCapacity(1250)
        for mod in PicoLocalizationCatalog.modules {
            for entry in mod.entries {
                merged[entry.key] = entry.en
            }
        }
        for (k, v) in shellEn {
            merged[k] = v
        }
        return merged
    }()
}
