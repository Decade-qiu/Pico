import AppKit
import Foundation
import SwiftUI

// MARK: - Clash Rule Specification, Validation & In-Memory Draft Intent (M2/M3 -> M4 Handoff)

public enum ClashRuleFormat: String, Codable, Sendable, Equatable, CaseIterable {
    case yaml
    case plain
}

public enum ClashRuleSpec: Sendable, Equatable, Hashable {
    case domainSuffix(String)
    case domain(String)
    case ipSingle(String)
    case ipCidr(String)
    case process(String)
    case processList([String])
}

public enum ClashRuleValidationError: Error, Sendable, Equatable {
    case emptyValue
    case unsafeCharacters
    case emptyTarget
    case unsafeTarget
    case unreliableProcessAttribution
    case blockedInPrivacyMode
}

/// Structured in-memory rule draft produced in M2/M3 for preview & clipboard copy.
/// Strictly NEVER mutates or activates any subscription profile in M2/M3 (handed off to M4 editor).
public struct RuleDraftIntent: Sendable, Equatable {
    public let spec: ClashRuleSpec
    public let policyTarget: String
    public let format: ClashRuleFormat
    public let previewText: String
    public let scopeSummary: String

    public init(
        spec: ClashRuleSpec,
        policyTarget: String,
        format: ClashRuleFormat,
        previewText: String,
        scopeSummary: String
    ) {
        self.spec = spec
        self.policyTarget = policyTarget
        self.format = format
        self.previewText = previewText
        self.scopeSummary = scopeSummary
    }
}

public enum ClashRuleGenerator {
    public static func isValidFieldValue(_ raw: String) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        for scalar in trimmed.unicodeScalars {
            if scalar == "\n" || scalar == "\r" || scalar == "\0" || scalar == "," || scalar == "\t" {
                return false
            }
            if scalar.value < 0x20 || scalar.value == 0x7F {
                return false
            }
        }
        return true
    }

    public static func isIpv6Literal(_ value: String) -> Bool {
        let clean = value.trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
        return clean.contains(":")
    }

    public static func isIpLiteral(_ value: String) -> Bool {
        let clean = value.trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
        return PrivacyRedactor.isIpAddress(clean)
    }

    private static func wrapLine(_ body: String, format: ClashRuleFormat) -> String {
        format == .yaml ? "- \(body)" : body
    }

    /// Validates inputs and builds Clash/Mihomo rule lines matching F08 `clashRuleLines` byte-for-byte.
    public static func buildDraft(
        spec: ClashRuleSpec,
        policyTarget: String,
        format: ClashRuleFormat = .yaml,
        privacyMode: Bool = false,
        findProcessOff: Bool = false,
        language: String = "zh"
    ) -> Result<RuleDraftIntent, ClashRuleValidationError> {
        if privacyMode {
            return .failure(.blockedInPrivacyMode)
        }
        let target = policyTarget.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !target.isEmpty else { return .failure(.emptyTarget) }
        guard isValidFieldValue(target) else { return .failure(.unsafeTarget) }

        let isEn = language == "en"
        switch spec {
        case .domainSuffix(let raw):
            let dom = raw.trimmingCharacters(in: .whitespacesAndNewlines).trimmingCharacters(in: CharacterSet(charactersIn: "."))
            guard !dom.isEmpty else { return .failure(.emptyValue) }
            guard isValidFieldValue(dom) else { return .failure(.unsafeCharacters) }
            if isIpLiteral(dom) {
                return buildDraft(spec: .ipSingle(dom), policyTarget: target, format: format, privacyMode: false, language: language)
            }
            let text = wrapLine("DOMAIN-SUFFIX,\(dom),\(target)", format: format)
            let scope = isEn ? "Root domain & subdomains: \(dom)" : "根域及全部子域：\(dom)"
            return .success(RuleDraftIntent(spec: spec, policyTarget: target, format: format, previewText: text, scopeSummary: scope))

        case .domain(let raw):
            let dom = raw.trimmingCharacters(in: .whitespacesAndNewlines).trimmingCharacters(in: CharacterSet(charactersIn: "."))
            guard !dom.isEmpty else { return .failure(.emptyValue) }
            guard isValidFieldValue(dom) else { return .failure(.unsafeCharacters) }
            if isIpLiteral(dom) {
                return buildDraft(spec: .ipSingle(dom), policyTarget: target, format: format, privacyMode: false, language: language)
            }
            let text = wrapLine("DOMAIN,\(dom),\(target)", format: format)
            let scope = isEn ? "Exact domain: \(dom)" : "精确域名：\(dom)"
            return .success(RuleDraftIntent(spec: spec, policyTarget: target, format: format, previewText: text, scopeSummary: scope))

        case .ipSingle(let raw):
            let ip = raw.trimmingCharacters(in: .whitespacesAndNewlines).trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
            guard !ip.isEmpty else { return .failure(.emptyValue) }
            guard isValidFieldValue(ip) else { return .failure(.unsafeCharacters) }
            let isV6 = isIpv6Literal(ip)
            let cidr = ip.contains("/") ? ip : (isV6 ? "\(ip)/128" : "\(ip)/32")
            let ruleType = isV6 ? "IP-CIDR6" : "IP-CIDR"
            let text = wrapLine("\(ruleType),\(cidr),\(target),no-resolve", format: format)
            let scope = isEn ? "Single IP address: \(cidr)" : "单个 IP 地址：\(cidr)"
            return .success(RuleDraftIntent(spec: spec, policyTarget: target, format: format, previewText: text, scopeSummary: scope))

        case .ipCidr(let raw):
            let cidr = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !cidr.isEmpty else { return .failure(.emptyValue) }
            guard isValidFieldValue(cidr) else { return .failure(.unsafeCharacters) }
            let ruleType = isIpv6Literal(cidr) ? "IP-CIDR6" : "IP-CIDR"
            let text = wrapLine("\(ruleType),\(cidr),\(target),no-resolve", format: format)
            let scope = isEn ? "IP network CIDR: \(cidr)" : "整个 IP 网段：\(cidr)"
            return .success(RuleDraftIntent(spec: spec, policyTarget: target, format: format, previewText: text, scopeSummary: scope))

        case .process(let raw):
            let proc = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            if findProcessOff || proc.lowercased() == "unknown" || proc == "__UNKNOWN__" {
                return .failure(.unreliableProcessAttribution)
            }
            guard !proc.isEmpty else { return .failure(.emptyValue) }
            guard isValidFieldValue(proc) else { return .failure(.unsafeCharacters) }
            let text = wrapLine("PROCESS-NAME,\(proc),\(target)", format: format)
            let scope = isEn ? "Process: \(proc)" : "进程：\(proc)"
            return .success(RuleDraftIntent(spec: spec, policyTarget: target, format: format, previewText: text, scopeSummary: scope))

        case .processList(let rawList):
            if findProcessOff {
                return .failure(.unreliableProcessAttribution)
            }
            var seen = Set<String>()
            var lines: [String] = []
            for item in rawList {
                let proc = item.trimmingCharacters(in: .whitespacesAndNewlines)
                if proc.isEmpty || proc.lowercased() == "unknown" || proc == "__UNKNOWN__" { continue }
                guard isValidFieldValue(proc) else { return .failure(.unsafeCharacters) }
                if seen.insert(proc).inserted {
                    lines.append(wrapLine("PROCESS-NAME,\(proc),\(target)", format: format))
                }
            }
            guard !lines.isEmpty else { return .failure(.unreliableProcessAttribution) }
            let text = lines.joined(separator: "\n")
            let scope = isEn ? "\(lines.count) processes" : "\(lines.count) 个进程"
            return .success(RuleDraftIntent(spec: spec, policyTarget: target, format: format, previewText: text, scopeSummary: scope))
        }
    }

    /// Redacted preview text safe to show when Privacy Mode is enabled (never copies real rule).
    public static func redactedPreview(
        spec: ClashRuleSpec,
        policyTarget: String,
        format: ClashRuleFormat,
        language: String
    ) -> String {
        let maskedTarget = PrivacyRedactor.shared.maskProxyGroup(policyTarget, language: language, active: true)
        switch spec {
        case .domainSuffix(let v):
            return wrapLine("DOMAIN-SUFFIX,\(PrivacyRedactor.shared.maskDomain(v, active: true)),\(maskedTarget)", format: format)
        case .domain(let v):
            return wrapLine("DOMAIN,\(PrivacyRedactor.shared.maskDomain(v, active: true)),\(maskedTarget)", format: format)
        case .ipSingle(let v):
            let ruleType = isIpv6Literal(v) ? "IP-CIDR6" : "IP-CIDR"
            let suffix = isIpv6Literal(v) ? "/128" : "/32"
            return wrapLine("\(ruleType),\(PrivacyRedactor.shared.maskDomain(v, active: true))\(suffix),\(maskedTarget),no-resolve", format: format)
        case .ipCidr(let v):
            let ruleType = isIpv6Literal(v) ? "IP-CIDR6" : "IP-CIDR"
            return wrapLine("\(ruleType),\(PrivacyRedactor.shared.maskDomain(v, active: true)),\(maskedTarget),no-resolve", format: format)
        case .process(let v):
            return wrapLine("PROCESS-NAME,\(PrivacyRedactor.shared.maskProcessName(v, language: language, active: true)),\(maskedTarget)", format: format)
        case .processList(let vals):
            return vals.prefix(5).map {
                wrapLine("PROCESS-NAME,\(PrivacyRedactor.shared.maskProcessName($0, language: language, active: true)),\(maskedTarget)", format: format)
            }.joined(separator: "\n")
        }
    }

    public static func buildPolicyChoices(extraGroups: [String] = []) -> [String] {
        var out = ["DIRECT", "PROXY"]
        var seen = Set(out.map { $0.uppercased() })
        for raw in extraGroups {
            let clean = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            let upper = clean.uppercased()
            guard !clean.isEmpty,
                  upper != "GLOBAL", upper != "__UNKNOWN__", upper != "REJECT", upper != "PASS", upper != "COMPATIBLE",
                  seen.insert(upper).inserted
            else { continue }
            out.append(clean)
            if out.count >= 8 { break }
        }
        return out
    }
}

// MARK: - CopyRuleMenu View

public struct CopyRuleMenuView: View {
    @Environment(\.picoTheme) private var theme

    public let spec: ClashRuleSpec
    public let policyChoices: [String]
    public let privacyMode: Bool
    public let findProcessOff: Bool
    public let language: String
    public let compactIconOnly: Bool
    public let onDraftCreated: ((RuleDraftIntent) -> Void)?

    @State private var format: ClashRuleFormat = .yaml
    @State private var previewDraft: RuleDraftIntent?
    @State private var errorNotice: String?

    public init(
        spec: ClashRuleSpec,
        policyChoices: [String] = ["DIRECT", "PROXY"],
        privacyMode: Bool,
        findProcessOff: Bool = false,
        language: String = "zh",
        compactIconOnly: Bool = false,
        onDraftCreated: ((RuleDraftIntent) -> Void)? = nil
    ) {
        self.spec = spec
        self.policyChoices = policyChoices.isEmpty ? ["DIRECT", "PROXY"] : policyChoices
        self.privacyMode = privacyMode
        self.findProcessOff = findProcessOff
        self.language = language
        self.compactIconOnly = compactIconOnly
        self.onDraftCreated = onDraftCreated
    }

    public var body: some View {
        let isEn = language == "en"
        Menu {
            if privacyMode {
                Text(isEn ? "Copying real rules is disabled in Privacy Mode." : "隐私模式下禁止复制真实规则。")
            } else {
                Section(isEn ? "Format" : "格式") {
                    Button {
                        format = .yaml
                    } label: {
                        if format == .yaml { Label("YAML (- RULE,…)", systemImage: "checkmark") }
                        else { Text("YAML (- RULE,…)") }
                    }
                    Button {
                        format = .plain
                    } label: {
                        if format == .plain { Label(isEn ? "Plain (RULE,…)" : "纯文本 (RULE,…)", systemImage: "checkmark") }
                        else { Text(isEn ? "Plain (RULE,…)" : "纯文本 (RULE,…)") }
                    }
                }
                Section(isEn ? "Copy Rule To Policy" : "生成并复制规则") {
                    ForEach(policyChoices, id: \.self) { target in
                        Button(target) {
                            generateAndCopy(target: target)
                        }
                    }
                }
                Section(isEn ? "Preview Draft (In-Memory)" : "预览内存规则草稿") {
                    ForEach(policyChoices.prefix(3), id: \.self) { target in
                        Button(isEn ? "Preview → \(target)" : "预览 → \(target)") {
                            generatePreviewOnly(target: target)
                        }
                    }
                }
            }
        } label: {
            if compactIconOnly {
                Image(systemName: "doc.on.doc")
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(theme.labelSecondary.color)
                    .frame(width: 26, height: 24)
                    .background(RoundedRectangle(cornerRadius: 6).fill(theme.surfaceControl.color))
                    .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(theme.separator.color, lineWidth: 0.5))
            } else {
                HStack(spacing: 4) {
                    Image(systemName: "doc.on.doc")
                        .font(.system(size: 11, weight: .medium))
                    Text(isEn ? "Copy Rule" : "复制规则")
                        .font(PicoTypography.control)
                        .lineLimit(1)
                }
                .foregroundStyle(theme.labelSecondary.color)
                .padding(.horizontal, 9)
                .frame(height: 28)
                .background(RoundedRectangle(cornerRadius: 7).fill(theme.surfaceControl.color))
                .overlay(RoundedRectangle(cornerRadius: 7).strokeBorder(theme.separator.color, lineWidth: 0.5))
            }
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .help(isEn ? "Copy Clash Rule" : "复制 Clash 规则")
        .sheet(item: Binding(
            get: { previewDraft.map { IdentifiableDraft(draft: $0) } },
            set: { if $0 == nil { previewDraft = nil } }
        )) { wrapped in
            rulePreviewSheet(draft: wrapped.draft, isEn: isEn)
        }
        .alert(isEn ? "Cannot Generate Rule" : "无法生成规则", isPresented: Binding(
            get: { errorNotice != nil },
            set: { if !$0 { errorNotice = nil } }
        )) {
            Button("OK") { errorNotice = nil }
        } message: {
            Text(errorNotice ?? "")
        }
    }

    private struct IdentifiableDraft: Identifiable {
        let id = UUID()
        let draft: RuleDraftIntent
    }

    private func generateAndCopy(target: String) {
        // Re-check privacy right before touching NSPasteboard
        guard !privacyMode else { return }
        switch ClashRuleGenerator.buildDraft(
            spec: spec,
            policyTarget: target,
            format: format,
            privacyMode: privacyMode,
            findProcessOff: findProcessOff,
            language: language
        ) {
        case .success(let draft):
            let pb = NSPasteboard.general
            pb.clearContents()
            pb.setString(draft.previewText, forType: .string)
            onDraftCreated?(draft)
        case .failure(let err):
            errorNotice = describe(err)
        }
    }

    private func generatePreviewOnly(target: String) {
        switch ClashRuleGenerator.buildDraft(
            spec: spec,
            policyTarget: target,
            format: format,
            privacyMode: privacyMode,
            findProcessOff: findProcessOff,
            language: language
        ) {
        case .success(let draft):
            previewDraft = draft
            onDraftCreated?(draft)
        case .failure(let err):
            errorNotice = describe(err)
        }
    }

    @ViewBuilder
    private func rulePreviewSheet(draft: RuleDraftIntent, isEn: Bool) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(isEn ? "Rule Draft Preview (Read-Only)" : "规则草稿预览（仅内存，不写入订阅）")
                .font(PicoTypography.title)
            Text(draft.scopeSummary)
                .font(PicoTypography.control)
                .foregroundStyle(.secondary)
            Text(privacyMode ? ClashRuleGenerator.redactedPreview(spec: draft.spec, policyTarget: draft.policyTarget, format: draft.format, language: language) : draft.previewText)
                .font(PicoTypography.code)
                .textSelection(.enabled)
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.secondary.opacity(0.1), in: RoundedRectangle(cornerRadius: 6))
            HStack {
                Spacer()
                if !privacyMode {
                    Button(isEn ? "Copy" : "复制") {
                        let pb = NSPasteboard.general
                        pb.clearContents()
                        pb.setString(draft.previewText, forType: .string)
                        previewDraft = nil
                    }
                    .buttonStyle(.borderedProminent)
                }
                Button(isEn ? "Close" : "关闭") {
                    previewDraft = nil
                }
                .keyboardShortcut(.cancelAction)
            }
        }
        .padding(18)
        .frame(width: 440)
    }

    private func describe(_ err: ClashRuleValidationError) -> String {
        let isEn = language == "en"
        switch err {
        case .emptyValue: return isEn ? "Rule value is empty." : "规则目标为空。"
        case .unsafeCharacters: return isEn ? "Input contains invalid line breaks or commas." : "输入包含换行、控制字符或破坏规则结构的逗号。"
        case .emptyTarget, .unsafeTarget: return isEn ? "Invalid policy target name." : "策略目标名称无效。"
        case .unreliableProcessAttribution: return isEn ? "Reliable process attribution is unavailable (find-process-mode may be off or unknown)." : "当前缺少可靠的进程归因（可能已关闭进程识别或为未知进程）。"
        case .blockedInPrivacyMode: return isEn ? "Real rule copy and draft prefill are disabled in Privacy Mode." : "隐私模式下禁止复制真实规则或生成原文草稿。"
        }
    }
}
