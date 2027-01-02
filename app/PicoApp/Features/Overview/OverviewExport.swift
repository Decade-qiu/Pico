import AppKit
import Foundation
import SwiftUI
import UniformTypeIdentifiers

public enum OverviewExportFormat: String, CaseIterable, Identifiable, Sendable {
    case csv
    case markdown
    case json

    public var id: String { rawValue }

    public var fileExtension: String {
        switch self {
        case .csv: return "csv"
        case .markdown: return "md"
        case .json: return "json"
        }
    }

    public var contentType: UTType {
        switch self {
        case .csv: return .commaSeparatedText
        case .markdown: return UTType(filenameExtension: "md") ?? .plainText
        case .json: return .json
        }
    }
}

/// Immutable frozen export content shared verbatim between preview, clipboard copy, and `NSSavePanel` write.
public struct FrozenOverviewExport: Sendable, Equatable {
    public let format: OverviewExportFormat
    public let anonymized: Bool
    public let content: String
    public let suggestedFileName: String
    public let appRowCount: Int
    public let domainRowCount: Int
    public let proxyRowCount: Int
    public let ruleRowCount: Int
}

public enum OverviewExportGenerator {
    public static let maxItemsPerDimension = 20

    public static func generate(
        snapshot: OverviewAppliedSnapshot,
        apps: [DeltaRankItem],
        domains: [DeltaRankItem],
        proxies: [DeltaRankItem],
        rules: [DeltaRankItem],
        format: OverviewExportFormat,
        anonymize: Bool,
        privacyMode: Bool,
        language: String
    ) -> FrozenOverviewExport {
        // Privacy Mode strictly enforces anonymization regardless of caller toggle
        let effectiveAnon = privacyMode || anonymize
        let redactor = PrivacyRedactor.shared

        let topApps = Array(apps.prefix(maxItemsPerDimension))
        let topDomains = Array(domains.prefix(maxItemsPerDimension))
        let topProxies = Array(proxies.prefix(maxItemsPerDimension))
        let topRules = Array(rules.prefix(maxItemsPerDimension))

        func displayName(_ item: DeltaRankItem, kind: OverviewDimension) -> String {
            guard effectiveAnon else { return item.name }
            switch kind {
            case .app: return redactor.maskAppName(item.name, stableKey: item.stableKey, language: language, active: true)
            case .domain: return redactor.maskDomain(item.name, active: true)
            case .proxy: return redactor.maskProxyNode(item.name, language: language, active: true)
            case .rule: return redactor.maskRule(item.name, language: language, active: true)
            }
        }

        let rangeLabel = TimeRangeHelpers.label(for: snapshot.queryKey.intent, language: language)
        let kpi = snapshot.kpi
        let content: String

        switch format {
        case .csv:
            var lines: [String] = []
            lines.append("section,name,up_bytes,down_bytes,total_bytes,connections,share")
            lines.append([
                "summary",
                TrafficFormatters.csvCell("proxy"),
                "\(kpi.proxyUp)", "\(kpi.proxyDown)", "\(kpi.proxyTotal)",
                "\(kpi.totalConns)",
                TrafficFormatters.csvCell(kpi.proxyShareText),
            ].joined(separator: ","))
            lines.append([
                "summary",
                TrafficFormatters.csvCell("direct"),
                "\(kpi.directUp)", "\(kpi.directDown)", "\(kpi.directTotal)",
                "\(kpi.totalConns)",
                TrafficFormatters.csvCell(TrafficFormatters.formatTrafficShare(part: kpi.directTotal, total: kpi.proxyShareDenominator)),
            ].joined(separator: ","))

            let sections: [(String, OverviewDimension, [DeltaRankItem])] = [
                ("app", .app, topApps),
                ("domain", .domain, topDomains),
                ("proxy", .proxy, topProxies),
                ("rule", .rule, topRules),
            ]
            for (secName, dim, items) in sections {
                for item in items {
                    let name = displayName(item, kind: dim)
                    let shareStr = TrafficFormatters.formatTrafficShare(
                        part: item.totalBytes,
                        total: max(kpi.activeTotalBytes, item.totalBytes)
                    )
                    lines.append([
                        secName,
                        TrafficFormatters.csvCell(name),
                        "\(item.upBytes)",
                        "\(item.downBytes)",
                        "\(item.totalBytes)",
                        "\(item.connCount)",
                        TrafficFormatters.csvCell(shareStr),
                    ].joined(separator: ","))
                }
            }
            content = lines.joined(separator: "\n") + "\n"

        case .markdown:
            var md: [String] = []
            md.append("# Pico Traffic Summary (\(rangeLabel))")
            md.append("")
            md.append("- Proxy: ↓ \(TrafficFormatters.formatBytes(kpi.proxyDown)) / ↑ \(TrafficFormatters.formatBytes(kpi.proxyUp)) (\(kpi.proxyShareText))")
            md.append("- Direct: ↓ \(TrafficFormatters.formatBytes(kpi.directDown)) / ↑ \(TrafficFormatters.formatBytes(kpi.directUp))")
            md.append("- Connections: \(kpi.totalConns)")
            md.append("")
            for (title, dim, items) in [
                ("Apps", OverviewDimension.app, topApps),
                ("Domains", OverviewDimension.domain, topDomains),
                ("Proxies", OverviewDimension.proxy, topProxies),
                ("Rules", OverviewDimension.rule, topRules),
            ] {
                md.append("## \(title)")
                md.append("| Name | Down | Up | Total | Conns |")
                md.append("|---|---:|---:|---:|---:|")
                for it in items {
                    md.append("| \(displayName(it, kind: dim)) | \(TrafficFormatters.formatBytes(it.downBytes)) | \(TrafficFormatters.formatBytes(it.upBytes)) | \(TrafficFormatters.formatBytes(it.totalBytes)) | \(it.connCount) |")
                }
                md.append("")
            }
            content = md.joined(separator: "\n")

        case .json:
            struct ExportRow: Encodable {
                let name: String
                let upBytes: UInt64
                let downBytes: UInt64
                let totalBytes: UInt64
                let connCount: UInt64
            }
            struct ExportSummary: Encodable {
                let range: String
                let scope: String
                let anonymized: Bool
                let proxyUp: UInt64
                let proxyDown: UInt64
                let directUp: UInt64
                let directDown: UInt64
                let totalConns: UInt64
                let apps: [ExportRow]
                let domains: [ExportRow]
                let proxies: [ExportRow]
                let rules: [ExportRow]
            }
            let payload = ExportSummary(
                range: rangeLabel,
                scope: snapshot.queryKey.filter.scope.rawValue,
                anonymized: effectiveAnon,
                proxyUp: kpi.proxyUp,
                proxyDown: kpi.proxyDown,
                directUp: kpi.directUp,
                directDown: kpi.directDown,
                totalConns: kpi.totalConns,
                apps: topApps.map { ExportRow(name: displayName($0, kind: .app), upBytes: $0.upBytes, downBytes: $0.downBytes, totalBytes: $0.totalBytes, connCount: $0.connCount) },
                domains: topDomains.map { ExportRow(name: displayName($0, kind: .domain), upBytes: $0.upBytes, downBytes: $0.downBytes, totalBytes: $0.totalBytes, connCount: $0.connCount) },
                proxies: topProxies.map { ExportRow(name: displayName($0, kind: .proxy), upBytes: $0.upBytes, downBytes: $0.downBytes, totalBytes: $0.totalBytes, connCount: $0.connCount) },
                rules: topRules.map { ExportRow(name: displayName($0, kind: .rule), upBytes: $0.upBytes, downBytes: $0.downBytes, totalBytes: $0.totalBytes, connCount: $0.connCount) }
            )
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
            let data = (try? encoder.encode(payload)) ?? Data("{}".utf8)
            content = String(data: data, encoding: .utf8) ?? "{}"
        }

        let suffix = effectiveAnon ? "-redacted" : ""
        let fileName = "pico-overview\(suffix).\(format.fileExtension)"
        return FrozenOverviewExport(
            format: format,
            anonymized: effectiveAnon,
            content: content,
            suggestedFileName: fileName,
            appRowCount: topApps.count,
            domainRowCount: topDomains.count,
            proxyRowCount: topProxies.count,
            ruleRowCount: topRules.count
        )
    }
}

public struct ExportPreviewSheet: View {
    @Environment(\.picoTheme) private var theme

    public let snapshot: OverviewAppliedSnapshot
    public let apps: [DeltaRankItem]
    public let domains: [DeltaRankItem]
    public let proxies: [DeltaRankItem]
    public let rules: [DeltaRankItem]
    public let privacyMode: Bool
    public let language: String
    public let shellCoordinator: ShellCoordinator
    public let hostWindow: NSWindow?
    public let onDismiss: () -> Void

    @State private var format: OverviewExportFormat = .csv
    @State private var anonymize: Bool = false
    @State private var statusMessage: String?

    public init(
        snapshot: OverviewAppliedSnapshot,
        apps: [DeltaRankItem],
        domains: [DeltaRankItem],
        proxies: [DeltaRankItem],
        rules: [DeltaRankItem],
        privacyMode: Bool,
        language: String,
        shellCoordinator: ShellCoordinator,
        hostWindow: NSWindow?,
        onDismiss: @escaping () -> Void
    ) {
        self.snapshot = snapshot
        self.apps = apps
        self.domains = domains
        self.proxies = proxies
        self.rules = rules
        self.privacyMode = privacyMode
        self.language = language
        self.shellCoordinator = shellCoordinator
        self.hostWindow = hostWindow
        self.onDismiss = onDismiss
    }

    private var frozen: FrozenOverviewExport {
        OverviewExportGenerator.generate(
            snapshot: snapshot,
            apps: apps,
            domains: domains,
            proxies: proxies,
            rules: rules,
            format: format,
            anonymize: anonymize,
            privacyMode: privacyMode,
            language: language
        )
    }

    public var body: some View {
        let isEn = language == "en"
        let current = frozen

        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(isEn ? "Export Summary Preview" : "导出摘要预览")
                    .font(PicoTypography.title)
                Spacer()
                Picker("", selection: $format) {
                    Text("CSV").tag(OverviewExportFormat.csv)
                    Text("Markdown").tag(OverviewExportFormat.markdown)
                    Text("JSON").tag(OverviewExportFormat.json)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .frame(width: 240)
            }

            HStack(spacing: 12) {
                Toggle(
                    isEn ? "Anonymize entities" : "匿名化实体名称",
                    isOn: Binding(
                        get: { privacyMode ? true : anonymize },
                        set: { if !privacyMode { anonymize = $0 } }
                    )
                )
                .disabled(privacyMode)
                if privacyMode {
                    Text(isEn ? "(Required in Privacy Mode)" : "（隐私模式下强制开启）")
                        .font(PicoTypography.micro)
                        .foregroundStyle(theme.statusWarn.color)
                }
                Spacer()
                Text(isEn ? "Up to 20 rows per dimension" : "每个维度最多 20 条")
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.labelTertiary.color)
            }

            ScrollView {
                Text(current.content)
                    .font(PicoTypography.codeMicro)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(10)
            }
            .frame(minHeight: 240, maxHeight: 340)
            .background(theme.surfaceCard.color, in: RoundedRectangle(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(theme.separator.color))

            if let statusMessage {
                Text(statusMessage)
                    .font(PicoTypography.micro)
                    .foregroundStyle(theme.labelSecondary.color)
            }

            HStack {
                Button(isEn ? "Copy" : "复制") {
                    let pb = NSPasteboard.general
                    pb.clearContents()
                    pb.setString(current.content, forType: .string)
                    statusMessage = isEn ? "Copied to clipboard." : "已复制到剪贴板。"
                }
                Button(isEn ? "Save File…" : "保存文件…") {
                    Task {
                        guard let url = await shellCoordinator.pickExportDestination(
                            title: isEn ? "Save Traffic Summary" : "保存流量摘要",
                            suggestedFileName: current.suggestedFileName,
                            contentType: current.format.contentType,
                            attachedTo: hostWindow
                        ) else {
                            return // Cancel writes nothing
                        }
                        do {
                            try Data(current.content.utf8).write(to: url, options: [.atomic])
                            statusMessage = isEn ? "Saved." : "已保存。"
                        } catch {
                            statusMessage = isEn ? "Save failed; preview preserved for retry." : "保存失败，已保留预览供重试。"
                        }
                    }
                }
                .buttonStyle(.borderedProminent)
                Spacer()
                Button(isEn ? "Close" : "关闭", action: onDismiss)
                    .keyboardShortcut(.cancelAction)
            }
        }
        .padding(18)
        .frame(width: 640)
    }
}
