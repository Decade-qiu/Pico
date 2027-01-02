import Foundation
import SwiftUI

/// Session-stable, bounded privacy redactor matching `tests/fixtures/ui-behavior-spec.json`.
/// Raw keys are used strictly for backend queries/identity; display models pass through
/// `PrivacyRedactor` BEFORE reaching SwiftUI text, tooltips, menus, VoiceOver, copy, or export.
public final class PrivacyRedactor: @unchecked Sendable {
    public static let shared = PrivacyRedactor()
    public static let maxRegistryPerCategory = 5000

    public enum Category: Hashable, Sendable {
        case app, process, domain, subdomain, ip, node, group, rule, keyword, subscription
    }

    public static let builtinUnmaskedProxyKeywords: Set<String> = [
        "DIRECT", "REJECT", "REJECT-DROP", "REJECT-TINYGIF", "REJECT-NO-DROP",
        "PASS", "COMPATIBLE", "GLOBAL",
    ]

    public static let preserveDomains: Set<String> = [
        "unknown", "198.18.0.0/15",
    ]

    private static let multiPartTLDs: Set<String> = [
        "co.uk", "org.uk", "ac.uk", "com.cn", "net.cn", "org.cn", "gov.cn",
        "com.hk", "com.tw", "co.jp", "ne.jp", "or.jp", "com.au", "com.sg",
        "com.br", "co.kr",
    ]

    private let lock = NSLock()
    private var registries: [Category: [String: Int]] = [:]

    public init() {}

    public func resetSession() {
        lock.lock()
        registries.removeAll(keepingCapacity: false)
        lock.unlock()
    }

    public func registryCount(for category: Category) -> Int {
        lock.lock()
        defer { lock.unlock() }
        return registries[category]?.count ?? 0
    }

    private func ordinal(for category: Category, rawKey: String) -> Int {
        let key = rawKey.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let lookup = key.isEmpty ? "__empty__" : key

        lock.lock()
        defer { lock.unlock() }

        var map = registries[category] ?? [:]
        if let existing = map[lookup] {
            return existing
        }
        if map.count >= Self.maxRegistryPerCategory {
            // Bounded memory: deterministic FNV-1a fallback in 1...9999
            var h: UInt32 = 2_166_136_261
            for byte in lookup.utf8 {
                h ^= UInt32(byte)
                h = h &* 16_777_619
            }
            return Int(h % 9999) + 1
        }
        let next = map.count + 1
        map[lookup] = next
        registries[category] = map
        return next
    }

    private static func pad2(_ n: Int) -> String {
        n < 10 ? "0\(n)" : "\(n)"
    }

    public static func isIpAddress(_ host: String) -> Bool {
        let s = host.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !s.isEmpty else { return false }
        if s.contains(":") {
            return s.allSatisfy { $0.isHexDigit || $0 == ":" || $0 == "." || $0 == "[" || $0 == "]" }
        }
        let parts = s.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 4 else { return false }
        return parts.allSatisfy { part in
            !part.isEmpty && part.count <= 3 && part.allSatisfy(\.isNumber) && (Int(part) ?? 256) <= 255
        }
    }

    private static func splitDomainParts(_ host: String) -> (root: String, sub: String?) {
        var clean = host.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        while clean.hasSuffix(".") { clean.removeLast() }
        let parts = clean.split(separator: ".").map(String.init)
        if parts.count <= 2 {
            return (clean, nil)
        }
        let lastTwo = "\(parts[parts.count - 2]).\(parts[parts.count - 1])"
        if multiPartTLDs.contains(lastTwo) && parts.count >= 3 {
            let root = parts.suffix(3).joined(separator: ".")
            let sub = parts.count > 3 ? parts.dropLast(3).joined(separator: ".") : nil
            return (root, sub)
        }
        let root = parts.suffix(2).joined(separator: ".")
        let sub = parts.dropLast(2).joined(separator: ".")
        return (root, sub)
    }

    public func maskAppName(_ name: String, stableKey: String? = nil, language: String, active: Bool) -> String {
        guard active, !name.isEmpty else { return name }
        let ord = ordinal(for: .app, rawKey: stableKey ?? name)
        return language == "en" ? "App \(Self.pad2(ord))" : "应用 \(Self.pad2(ord))"
    }

    public func maskProcessName(_ proc: String, stableKey: String? = nil, language: String, active: Bool) -> String {
        guard active, !proc.isEmpty else { return proc }
        if let sepRange = proc.range(of: " · ") {
            let appPart = String(proc[..<sepRange.lowerBound])
            let procPart = String(proc[sepRange.upperBound...])
            let keyParts = stableKey?.split(separator: "\0", maxSplits: 1).map(String.init)
            let maskedApp = maskAppName(appPart, stableKey: keyParts?.first, language: language, active: true)
            let maskedProc = maskProcessName(procPart, stableKey: stableKey ?? procPart, language: language, active: true)
            return "\(maskedApp) · \(maskedProc)"
        }
        let ord = ordinal(for: .process, rawKey: stableKey ?? proc)
        return "proc-\(Self.pad2(ord))"
    }

    public func maskDomain(_ domain: String, active: Bool) -> String {
        guard active, !domain.isEmpty else { return domain }
        let trimmed = domain.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return trimmed }
        if trimmed.lowercased() == "unknown" || Self.preserveDomains.contains(trimmed) {
            return trimmed
        }
        if let slashIdx = trimmed.firstIndex(of: "/") {
            let base = String(trimmed[..<slashIdx])
            let prefixLen = String(trimmed[trimmed.index(after: slashIdx)...])
            if Self.isIpAddress(base) {
                let ord = ordinal(for: .ip, rawKey: trimmed)
                if base.contains(":") {
                    return "2001:db8:\(String(ord, radix: 16))::/\(prefixLen)"
                }
                let third = 100 + (ord % 150)
                return "198.51.\(third).0/\(prefixLen)"
            }
        }
        if Self.isIpAddress(trimmed) {
            let ord = ordinal(for: .ip, rawKey: trimmed)
            if trimmed.contains(":") {
                return "2001:db8::\(String(ord, radix: 16))"
            }
            let last = ((ord - 1) % 250) + 1
            let third = 100 + ((ord - 1) / 250)
            return "198.51.\(third).\(last)"
        }
        let parts = Self.splitDomainParts(trimmed)
        let rootOrd = ordinal(for: .domain, rawKey: parts.root)
        let maskedRoot = "domain-\(Self.pad2(rootOrd)).example"
        guard let sub = parts.sub, !sub.isEmpty else {
            return maskedRoot
        }
        let subOrd = ordinal(for: .subdomain, rawKey: "\(parts.root)\0\(sub)")
        return "sub-\(subOrd).\(maskedRoot)"
    }

    public func maskProxyNode(_ name: String, language: String, active: Bool) -> String {
        guard !name.isEmpty else { return name }
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed == "__UNKNOWN__" {
            return language == "en" ? "Unknown Exit" : "未知出口"
        }
        guard active else { return name }
        if Self.builtinUnmaskedProxyKeywords.contains(trimmed.uppercased()) {
            return name
        }
        let ord = ordinal(for: .node, rawKey: name)
        return language == "en" ? "Node \(Self.pad2(ord))" : "节点 \(Self.pad2(ord))"
    }

    public func maskProxyGroup(_ name: String, language: String, active: Bool) -> String {
        guard !name.isEmpty else { return name }
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed == "__UNKNOWN__" {
            return language == "en" ? "Unknown Exit" : "未知出口"
        }
        guard active else { return name }
        if Self.builtinUnmaskedProxyKeywords.contains(trimmed.uppercased()) {
            return name
        }
        let ord = ordinal(for: .group, rawKey: name)
        return language == "en" ? "Group \(Self.pad2(ord))" : "策略组 \(Self.pad2(ord))"
    }

    public func maskProxyChain(_ chain: String, language: String, active: Bool) -> String {
        guard !chain.isEmpty else { return chain }
        if chain.trimmingCharacters(in: .whitespacesAndNewlines) == "__UNKNOWN__" {
            return language == "en" ? "Unknown Exit" : "未知出口"
        }
        guard active else { return chain }
        let parts = chain.components(separatedBy: " > ")
        return parts.enumerated().map { idx, seg in
            let clean = seg.trimmingCharacters(in: .whitespacesAndNewlines)
            return idx == parts.count - 1
                ? maskProxyNode(clean, language: language, active: true)
                : maskProxyGroup(clean, language: language, active: true)
        }.joined(separator: " > ")
    }

    public func maskTargetGroups(_ groups: String, language: String, active: Bool) -> String {
        guard active, !groups.isEmpty else { return groups }
        return groups.components(separatedBy: " · ")
            .map { maskProxyGroup($0.trimmingCharacters(in: .whitespacesAndNewlines), language: language, active: true) }
            .joined(separator: " · ")
    }

    public func maskRule(_ ruleFull: String, language: String, active: Bool) -> String {
        guard !ruleFull.isEmpty else { return ruleFull }
        let trimmed = ruleFull.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed == "__UNKNOWN__" {
            return language == "en" ? "Unknown Rule" : "未知规则"
        }
        guard active else { return ruleFull }
        let upper = trimmed.uppercased()
        if upper == "MATCH" || upper == "FINAL" { return trimmed }

        guard let commaIdx = trimmed.firstIndex(of: ",") else {
            let ord = ordinal(for: .rule, rawKey: trimmed)
            return "RULE-\(Self.pad2(ord))"
        }
        let ruleType = String(trimmed[..<commaIdx]).trimmingCharacters(in: .whitespacesAndNewlines)
        let payload = String(trimmed[trimmed.index(after: commaIdx)...]).trimmingCharacters(in: .whitespacesAndNewlines)
        let typeUpper = ruleType.uppercased()

        if typeUpper == "GEOIP", payload.count >= 2 && payload.count <= 4, payload.allSatisfy(\.isLetter) {
            return "\(ruleType),\(payload)"
        }
        if typeUpper.contains("DOMAIN") {
            return "\(ruleType),\(maskDomain(payload, active: true))"
        }
        if typeUpper.contains("IP-CIDR") || typeUpper.contains("IP_CIDR") {
            let parts = payload.split(separator: ",", maxSplits: 1).map(String.init)
            let cidr = parts[0].trimmingCharacters(in: .whitespacesAndNewlines)
            let masked = maskDomain(cidr, active: true)
            if parts.count > 1 {
                return "\(ruleType),\(masked),\(parts[1])"
            }
            return "\(ruleType),\(masked)"
        }
        if typeUpper.contains("PROCESS") {
            return "\(ruleType),\(maskProcessName(payload, stableKey: payload, language: language, active: true))"
        }
        let ord = ordinal(for: .rule, rawKey: trimmed)
        return "\(ruleType),target-\(Self.pad2(ord))"
    }

    public func maskSubscriptionName(_ name: String, language: String, active: Bool) -> String {
        guard active, !name.isEmpty else { return name }
        let ord = ordinal(for: .subscription, rawKey: name)
        return language == "en" ? "Subscription \(Self.pad2(ord))" : "订阅 \(Self.pad2(ord))"
    }

    public func maskUrl(_ rawUrl: String, active: Bool) -> String {
        guard active, !rawUrl.isEmpty else { return rawUrl }
        if let comps = URLComponents(string: rawUrl), let scheme = comps.scheme, let host = comps.host {
            let proto = "\(scheme):"
            if host == "127.0.0.1" || host == "localhost" {
                return "\(proto)//\(host):****"
            }
            return "\(proto)//masked.example/****"
        }
        return "http://masked.example:****"
    }

    public func maskKeyword(_ keyword: String, language: String, active: Bool) -> String {
        guard active, !keyword.isEmpty else { return keyword }
        let ord = ordinal(for: .keyword, rawKey: keyword)
        return language == "en" ? "Keyword \(Self.pad2(ord))" : "关键词 \(Self.pad2(ord))"
    }

    public func maskChipLabel(
        kind: String,
        label: String,
        stableKey: String? = nil,
        language: String,
        active: Bool
    ) -> String {
        guard active else { return label }
        switch kind {
        case "app":
            return maskAppName(label, stableKey: stableKey, language: language, active: true)
        case "process":
            return maskProcessName(label, stableKey: stableKey, language: language, active: true)
        case "domain":
            return maskDomain(label, active: true)
        case "exitNode":
            return maskProxyNode(label, language: language, active: true)
        case "entryGroup":
            return maskProxyGroup(label, language: language, active: true)
        case "rule":
            return maskRule(label, language: language, active: true)
        case "keyword":
            return maskKeyword(label, language: language, active: true)
        default:
            return label
        }
    }
}

/// Visual marker modifier for privacy-redacted UI elements (never replaces string-level redaction).
public struct PicoPrivacyIndicatorModifier: ViewModifier {
    let privacyMode: Bool

    public func body(content: Content) -> some View {
        content
            .privacySensitive(privacyMode)
    }
}

extension View {
    public func picoPrivacySensitive(_ privacyMode: Bool) -> some View {
        modifier(PicoPrivacyIndicatorModifier(privacyMode: privacyMode))
    }
}
