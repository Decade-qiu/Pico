import AppKit
import Foundation
import PicoCoreKit
import XCTest

/// T02 · Theme, Localization, Formatters & Privacy Redaction Tests:
/// Verifies every vector in `f08-ui-vectors.json`, all 1,163 bilingual pairs + M1 shell keys
/// with zero missing keys or placeholder mismatches, all 4×2 themes / 8 accents / 8 chart palettes,
/// pure-integer 64-bit formatting, and zero raw-text leakage under Privacy Mode.
final class ThemeLocalizationPrivacyTests: XCTestCase {
    private func loadJSONFixture(_ relativePath: String) throws -> JSONValue {
        let url = ABILayoutAndCapabilityTests.repoRoot().appendingPathComponent(relativePath)
        let data = try Data(contentsOf: url)
        return try JSONDecoder().decode(JSONValue.self, from: data)
    }

    // MARK: - F08 Appearance, Routing Mode, Traffic Share, Coverage Percent, CSV Protection

    func testF08AppearanceVectorsAndAllThemeAccentChartCombinations() throws {
        let f08 = try loadJSONFixture("tests/fixtures/f08-ui-vectors.json")
        guard let cases = f08["appearanceResolution"]?.arrayValue else {
            XCTFail("Missing appearanceResolution in f08-ui-vectors.json")
            return
        }

        // Case 0: invalid mode/theme fall back to defaults
        let c0 = cases[0]
        let norm0 = NormalizedAppearance(
            mode: c0["mode"]?.stringValue ?? "sepia",
            themeId: c0["themeId"]?.stringValue ?? "nord",
            accentId: "unknown_accent",
            chartPaletteId: "unknown_palette",
            vibrancy: "unknown_vib"
        )
        XCTAssertEqual(norm0.mode, "system")
        XCTAssertEqual(norm0.themeId, "native")
        XCTAssertEqual(norm0.accentId, "blue")
        XCTAssertEqual(norm0.chartPaletteId, "classic")
        XCTAssertEqual(norm0.vibrancy, "auto")

        // Remaining F08 appearance resolution vectors
        for item in cases.dropFirst() {
            let themeId = item["themeId"]?.stringValue ?? "native"
            let appearance = item["appearance"]?.stringValue ?? "light"
            let vibrancy = item["vibrancy"]?.stringValue ?? "auto"
            let isDark = appearance == "dark"
            let resolved = PicoThemePalette.resolve(
                mode: appearance,
                themeId: themeId,
                vibrancy: vibrancy,
                systemDark: isDark
            )
            if let expTheme = item["effectiveTheme"]?.stringValue {
                XCTAssertEqual(resolved.effectiveThemeId, expTheme, "theme=\(themeId) dark=\(isDark)")
            }
            if let expVib = item["expectedVibrancyOn"]?.boolValue {
                XCTAssertEqual(resolved.vibrancyEnabled, expVib, "vib=\(vibrancy) theme=\(themeId) dark=\(isDark)")
            }
        }

        // Exhaustive matrix: 4 themes × 2 appearances
        for theme in ["native", "oled", "graphite", "paper"] {
            for dark in [false, true] {
                let p = PicoThemePalette.resolve(mode: dark ? "dark" : "light", themeId: theme, systemDark: dark)
                switch (theme, dark) {
                case ("oled", true):
                    XCTAssertEqual(p.effectiveThemeId, "oled")
                    XCTAssertFalse(p.vibrancyEnabled)
                    XCTAssertEqual(p.surfaceCanvas, PicoRGBA(hex: 0x000000))
                case ("oled", false):
                    XCTAssertEqual(p.effectiveThemeId, "native")
                    XCTAssertTrue(p.vibrancyEnabled)
                case ("paper", false):
                    XCTAssertEqual(p.effectiveThemeId, "paper")
                    XCTAssertEqual(p.surfaceCanvas, PicoRGBA(hex: 0xF6F0E6))
                case ("paper", true):
                    XCTAssertEqual(p.effectiveThemeId, "native")
                case ("graphite", _):
                    XCTAssertEqual(p.effectiveThemeId, "graphite")
                default:
                    XCTAssertEqual(p.effectiveThemeId, "native")
                }
            }
        }

        // All 8 accents & 8 chart palettes produce distinct valid RGBA colors
        var accentLightColors = Set<PicoRGBA>()
        for acc in NormalizedAppearance.validAccents {
            let p = PicoThemePalette.resolve(mode: "light", accentId: acc)
            accentLightColors.insert(p.accent)
        }
        XCTAssertEqual(accentLightColors.count, 8)

        var chartPairs = Set<String>()
        for cp in NormalizedAppearance.validChartPalettes {
            let p = PicoThemePalette.resolve(mode: "dark", chartPaletteId: cp)
            chartPairs.insert("\(p.metricDown.r),\(p.metricDown.g),\(p.metricUp.r),\(p.metricUp.g)")
        }
        XCTAssertEqual(chartPairs.count, 8)

        // Accessibility: Reduce Transparency forces vibrancy off even when vibrancy == "on"
        let reduced = PicoThemePalette.resolve(mode: "dark", themeId: "native", vibrancy: "on", reduceTransparency: true)
        XCTAssertFalse(reduced.vibrancyEnabled)
    }

    func testF08TrafficShareCoveragePercentRoutingModeAndCSVVectors() throws {
        let f08 = try loadJSONFixture("tests/fixtures/f08-ui-vectors.json")

        for item in f08["routingMode"]?.arrayValue ?? [] {
            let input = item["input"]?.stringValue ?? ""
            let res = TrafficFormatters.normalizeRoutingMode(input)
            XCTAssertEqual(res.normalized, item["normalized"]?.stringValue)
            XCTAssertEqual(res.display, item["display"]?.stringValue)
            XCTAssertEqual(res.nextQuickToggle, item["nextQuickToggle"]?.stringValue)
        }

        for item in f08["trafficShare"]?.arrayValue ?? [] {
            let part = item["part"]?.uint64Value ?? 0
            let total = item["total"]?.uint64Value ?? 0
            let expected = item["expected"]?.stringValue ?? ""
            XCTAssertEqual(TrafficFormatters.formatTrafficShare(part: part, total: total), expected)
        }

        for item in f08["coveragePercent"]?.arrayValue ?? [] {
            let covered = item["covered"]?.uint64Value ?? 0
            let total = item["total"]?.uint64Value ?? 0
            let expected = item["expected"]?.stringValue ?? ""
            XCTAssertEqual(TrafficFormatters.formatCoveragePercent(covered: covered, total: total), expected)
        }

        for item in f08["csvProtection"]?.arrayValue ?? [] {
            let input = item["input"]?.stringValue ?? ""
            let expected = item["expected"]?.stringValue ?? ""
            XCTAssertEqual(TrafficFormatters.csvCell(input), expected, "CSV mismatch for \(input.debugDescription)")
        }

        // Large UInt64 formatting (no Double precision collapse or overflow near UInt64.max)
        XCTAssertEqual(TrafficFormatters.formatBytes(0), "0 B")
        XCTAssertEqual(TrafficFormatters.formatBytes(1024), "1.00 KB")
        XCTAssertEqual(TrafficFormatters.formatBytes(1536), "1.50 KB")
        XCTAssertEqual(TrafficFormatters.formatBytes(10 * 1024), "10.0 KB")
        XCTAssertEqual(TrafficFormatters.formatRate(1024 * 1024), "1.00 MB/s")
        XCTAssertEqual(TrafficFormatters.formatBytes(UInt64.max), "16.0 EB")
        XCTAssertEqual(TrafficFormatters.formatTrafficShare(part: UInt64.max - 1, total: UInt64.max), ">99.9%")
        XCTAssertEqual(TrafficFormatters.formatSignedBytes(Int64.min), "\(TrafficFormatters.minusSign)8.00 EB")
    }

    // MARK: - Complete 1,163-Key Bilingual Catalog & Placeholder Parity

    func testBilingualCatalogZeroDuplicatesFullKeyAndPlaceholderParity() throws {
        // 1. Zero duplicate keys inside compiled catalog modules
        XCTAssertTrue(PicoLocalizationCatalog.duplicateKeys().isEmpty, "Duplicate keys found in LocalizationCatalog")

        // 2. Exact parity between compiled zh and en dictionaries
        XCTAssertEqual(Set(PicoStrings.zh.keys), Set(PicoStrings.en.keys), "zh and en keys diverged")

        // 3. Verify all 1,163 fixture keys exist verbatim in compiled tables
        let catalog = try loadJSONFixture("tests/fixtures/i18n-catalog.json")
        guard let fixtureZh = catalog["zh"]?.objectValue,
              let fixtureEn = catalog["en"]?.objectValue
        else {
            XCTFail("Failed to parse i18n-catalog.json")
            return
        }
        XCTAssertEqual(fixtureZh.count, 1163)
        for (key, val) in fixtureZh {
            XCTAssertNotNil(PicoStrings.zh[key], "Missing compiled zh key: \(key)")
            XCTAssertNotNil(PicoStrings.en[key], "Missing compiled en key: \(key)")
            if PicoStrings.shellZh[key] == nil {
                XCTAssertEqual(PicoStrings.zh[key], val.stringValue)
                XCTAssertEqual(PicoStrings.en[key], fixtureEn[key]?.stringValue)
            }
        }

        // 4. Every single key has identical named `{placeholder}` sets in zh and en
        for key in PicoStrings.zh.keys {
            let zhStr = PicoStrings.zh[key] ?? ""
            let enStr = PicoStrings.en[key] ?? ""
            XCTAssertEqual(
                PicoStrings.placeholderNames(in: zhStr),
                PicoStrings.placeholderNames(in: enStr),
                "Placeholder mismatch for key '\(key)': zh='\(zhStr)' en='\(enStr)'"
            )
        }

        // 5. Named placeholder interpolation works independent of order
        let zh = PicoStrings(language: "zh")
        let en = PicoStrings(language: "en")
        XCTAssertEqual(zh.t("audit.resultCount", ["from": "1", "to": "50", "total": "120"]), "第 1–50 项，共 120 项")
        XCTAssertEqual(en.t("audit.resultCount", ["total": "120", "to": "50", "from": "1"]), "1–50 of 120")
    }

    // MARK: - Privacy Redaction & Zero Leakage

    func testPrivacyRedactorStabilityBoundedRegistriesAndZeroRawLeakage() {
        let redactor = PrivacyRedactor()
        let markerApp = "SecretPrivateApp_XYZ99"
        let markerDomain = "secret.internal-corp.co.uk"
        let markerNode = "HK-SecretVIP-09"
        let markerGroup = "CorpProxyGroup"
        let markerSub = "MyPaidSub2026"
        let markerUrl = "https://sub.secret-provider.io/api/v1?token=TOPSECRET"

        // Same-session stability
        let appZh1 = redactor.maskAppName(markerApp, stableKey: "com.secret.app", language: "zh", active: true)
        let appZh2 = redactor.maskAppName(markerApp, stableKey: "com.secret.app", language: "zh", active: true)
        let appEn = redactor.maskAppName(markerApp, stableKey: "com.secret.app", language: "en", active: true)
        XCTAssertEqual(appZh1, "应用 01")
        XCTAssertEqual(appZh1, appZh2)
        XCTAssertEqual(appEn, "App 01")
        XCTAssertFalse(appZh1.contains(markerApp))

        // Multi-part TLD subdomain + root masking
        let dom = redactor.maskDomain(markerDomain, active: true)
        XCTAssertEqual(dom, "sub-1.domain-01.example")
        XCTAssertFalse(dom.contains("secret"))
        XCTAssertFalse(dom.contains("internal-corp"))

        // Preserved exceptions & builtin proxy keywords
        XCTAssertEqual(redactor.maskDomain("unknown", active: true), "unknown")
        XCTAssertEqual(redactor.maskDomain("198.18.0.0/15", active: true), "198.18.0.0/15")
        for kw in PrivacyRedactor.builtinUnmaskedProxyKeywords {
            XCTAssertEqual(redactor.maskProxyNode(kw, language: "en", active: true), kw)
        }

        // IPv4 & IPv6 masking formats
        XCTAssertEqual(redactor.maskDomain("1.2.3.4", active: true), "198.51.100.1")
        XCTAssertEqual(redactor.maskDomain("2606:4700::1111", active: true), "2001:db8::2")

        // Proxy node, group, chain, rule, subscription, URL
        XCTAssertEqual(redactor.maskProxyNode(markerNode, language: "zh", active: true), "节点 01")
        XCTAssertEqual(redactor.maskProxyGroup(markerGroup, language: "en", active: true), "Group 01")
        let chain = redactor.maskProxyChain("\(markerGroup) > \(markerNode)", language: "en", active: true)
        XCTAssertEqual(chain, "Group 01 > Node 01")
        XCTAssertFalse(chain.contains(markerNode))
        XCTAssertFalse(chain.contains(markerGroup))

        XCTAssertEqual(redactor.maskRule("MATCH", language: "en", active: true), "MATCH")
        XCTAssertEqual(redactor.maskRule("GEOIP,CN", language: "en", active: true), "GEOIP,CN")
        let domainRule = redactor.maskRule("DOMAIN-SUFFIX,\(markerDomain)", language: "en", active: true)
        XCTAssertFalse(domainRule.contains("internal-corp"))
        XCTAssertTrue(domainRule.hasPrefix("DOMAIN-SUFFIX,"))

        XCTAssertEqual(redactor.maskSubscriptionName(markerSub, language: "en", active: true), "Subscription 01")
        XCTAssertEqual(redactor.maskUrl("http://127.0.0.1:9090", active: true), "http://127.0.0.1:****")
        XCTAssertEqual(redactor.maskUrl(markerUrl, active: true), "https://masked.example/****")
        XCTAssertFalse(redactor.maskUrl(markerUrl, active: true).contains("TOPSECRET"))

        // Bounded registry cap at 5,000
        for i in 0..<5050 {
            _ = redactor.maskKeyword("kw-\(i)", language: "en", active: true)
        }
        XCTAssertEqual(redactor.registryCount(for: .keyword), PrivacyRedactor.maxRegistryPerCategory)
    }

    @MainActor
    func testLateIconResultDroppedWhenPrivacyToggledInFlight() async throws {
        let base = FileManager.default.temporaryDirectory
            .appendingPathComponent("pico-priv-icon-\(UUID().uuidString)", isDirectory: true)
        let iconsDir = base.appendingPathComponent("icons", isDirectory: true)
        try FileManager.default.createDirectory(at: iconsDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: base) }

        let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: 2, pixelsHigh: 2,
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
            colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
        )!
        let png = rep.representation(using: .png, properties: [:]) ?? Data()
        try png.write(to: iconsDir.appendingPathComponent("v2_secret_app.png"))

        let loader = AppIconLoader()
        final class Gate: @unchecked Sendable {
            private let lock = NSLock()
            var cont: CheckedContinuation<Data?, Never>?
            var started: CheckedContinuation<Void, Never>?
            func waitStarted() async {
                await withCheckedContinuation { c in
                    lock.lock()
                    if cont != nil {
                        lock.unlock()
                        c.resume()
                    } else {
                        started = c
                        lock.unlock()
                    }
                }
            }
            func hold() async -> Data? {
                await withCheckedContinuation { c in
                    lock.lock()
                    cont = c
                    let s = started
                    started = nil
                    lock.unlock()
                    s?.resume()
                }
            }
            func release(_ data: Data?) {
                lock.lock()
                let c = cont
                cont = nil
                lock.unlock()
                c?.resume(returning: data)
            }
        }
        let gate = Gate()

        // Start async load, wait until it is genuinely in-flight, toggle privacy, then deliver late bytes
        let task = Task {
            await loader.loadIcon(
                cacheKey: "v2_secret_app.png",
                iconsDirectory: iconsDir,
                privacyMode: false,
                fileReader: { _ in await gate.hold() }
            )
        }
        await gate.waitStarted()
        loader.invalidateForPrivacyToggle()
        gate.release(png)
        let lateResult = await task.value
        XCTAssertNil(lateResult, "In-flight icon decode must not return after privacy toggle")
        XCTAssertNil(loader.cachedIcon(cacheKey: "v2_secret_app.png", privacyMode: false))
    }
}
