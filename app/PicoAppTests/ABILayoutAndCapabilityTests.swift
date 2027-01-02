import CPicoFFI
import Foundation
import PicoCoreKit
import XCTest

final class ABILayoutAndCapabilityTests: XCTestCase {
    static func repoRoot() -> URL {
        if let envRoot = ProcessInfo.processInfo.environment["PICO_REPO_ROOT"], !envRoot.isEmpty {
            return URL(fileURLWithPath: envRoot, isDirectory: true)
        }
        // Fallback relative to source file path
        return URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent() // PicoAppTests
            .deletingLastPathComponent() // app
            .deletingLastPathComponent() // repo root
    }

    func testWaveTickV1MemoryLayoutAndBigIntPreservation() {
        XCTAssertEqual(MemoryLayout<PicoWaveTickV1>.size, 80)
        XCTAssertEqual(MemoryLayout<PicoWaveTickV1>.alignment, 8)
        XCTAssertEqual(MemoryLayout<PicoWaveTickV1>.offset(of: \.ts), 0)
        XCTAssertEqual(MemoryLayout<PicoWaveTickV1>.offset(of: \.up_rate), 8)
        XCTAssertEqual(MemoryLayout<PicoWaveTickV1>.offset(of: \.down_rate), 16)
        XCTAssertEqual(MemoryLayout<PicoWaveTickV1>.offset(of: \.today_proxy_up), 24)
        XCTAssertEqual(MemoryLayout<PicoWaveTickV1>.offset(of: \.today_proxy_down), 32)
        XCTAssertEqual(MemoryLayout<PicoWaveTickV1>.offset(of: \.today_direct_up), 40)
        XCTAssertEqual(MemoryLayout<PicoWaveTickV1>.offset(of: \.today_direct_down), 48)
        XCTAssertEqual(MemoryLayout<PicoWaveTickV1>.offset(of: \.active_conns), 56)
        XCTAssertEqual(MemoryLayout<PicoWaveTickV1>.offset(of: \.core_memory_bytes), 64)
        XCTAssertEqual(MemoryLayout<PicoWaveTickV1>.offset(of: \.connected), 72)
        XCTAssertEqual(MemoryLayout<PicoWaveTickV1>.offset(of: \.backend_mode), 73)
        XCTAssertEqual(MemoryLayout<PicoWaveTickV1>.offset(of: \.find_process_off), 74)

        // > 2^53 integers must survive without Double precision loss
        let over53: UInt64 = (1 << 55) + 123_456_789
        let maxMinusOne: UInt64 = UInt64.max - 1
        var raw = PicoWaveTickV1()
        raw.ts = -42
        raw.up_rate = over53
        raw.down_rate = maxMinusOne
        raw.today_proxy_up = over53 + 3
        raw.today_proxy_down = over53 + 7
        raw.today_direct_up = 0
        raw.today_direct_down = 1
        raw.active_conns = 99
        raw.core_memory_bytes = over53 + 11
        raw.connected = 1
        raw.backend_mode = 99 // unknown mode
        raw.find_process_off = 1

        let swiftTick = PicoWaveTick(cTick: raw)
        XCTAssertEqual(swiftTick.ts, -42)
        XCTAssertEqual(swiftTick.upRate, over53)
        XCTAssertEqual(swiftTick.downRate, maxMinusOne)
        XCTAssertEqual(swiftTick.todayProxyUp, over53 + 3)
        XCTAssertEqual(swiftTick.todayProxyDown, over53 + 7)
        XCTAssertEqual(swiftTick.coreMemoryBytes, over53 + 11)
        XCTAssertTrue(swiftTick.connected)
        XCTAssertEqual(swiftTick.backendMode, .unknown)
        XCTAssertTrue(swiftTick.findProcessOff)
    }

    func testJSONDecodingEdgeCasesBigIntUnknownEnumsUnicodeAndNullables() throws {
        let over53: UInt64 = (1 << 56) + 987_654_321
        let sampleJSON = """
        {
          "bigInt": \(over53),
          "unicode": "香港节点 🚀 日本語",
          "empty": [],
          "nullable": null
        }
        """
        let decoded = try JSONDecoder().decode(JSONValue.self, from: Data(sampleJSON.utf8))
        XCTAssertEqual(decoded["bigInt"]?.uint64Value, over53)
        XCTAssertEqual(decoded["unicode"]?.stringValue, "香港节点 🚀 日本語")
        XCTAssertEqual(decoded["empty"]?.arrayValue, [])
        XCTAssertEqual(decoded["nullable"], .null)

        // Unknown enum resilience
        let unknownSource = try JSONDecoder().decode(PicoSource.self, from: Data("\"futureMode\"".utf8))
        XCTAssertEqual(unknownSource, .unknown)
        let unknownSp = try JSONDecoder().decode(SysProxyDisplayState.self, from: Data("\"quantum\"".utf8))
        XCTAssertEqual(unknownSp, .unknown)
        let unknownLog = try JSONDecoder().decode(LogStatus.self, from: Data("\"experimental\"".utf8))
        XCTAssertEqual(unknownLog, .unknown)

        // ABI preflight
        XCTAssertNoThrow(try PicoCoreClient.verifyABI())
        XCTAssertEqual(PicoCoreClient.realOsWriteCount(), 0)
    }

    func testCapabilityMatrix86EntriesMatchHeaderAndSwiftSources() throws {
        let root = Self.repoRoot()
        let matrixData = try Data(contentsOf: root.appendingPathComponent("tests/fixtures/capability-matrix.json"))
        let matrix = try JSONDecoder().decode(JSONValue.self, from: matrixData)
        guard let entries = matrix["entries"]?.arrayValue else {
            XCTFail("capability-matrix.json missing entries")
            return
        }
        XCTAssertEqual(entries.count, 86, "Expected exact 86 baseline capability entries")

        let header = try String(contentsOf: root.appendingPathComponent("core/pico-ffi/include/pico_ffi.h"), encoding: .utf8)
        let swiftAPI = try String(contentsOf: root.appendingPathComponent("app/PicoApp/Bridge/PicoCoreClient+API.swift"), encoding: .utf8)
        let swiftClient = try String(contentsOf: root.appendingPathComponent("app/PicoApp/Bridge/PicoCoreClient.swift"), encoding: .utf8)
        let swiftShellFiles = [
            "app/PicoApp/App/ShellCoordinator.swift",
            "app/PicoApp/App/WindowCoordinator.swift",
            "app/PicoApp/App/WindowSessionStore.swift",
            "app/PicoApp/App/AppearanceController.swift",
        ]
        let swiftShellCombined = try swiftShellFiles
            .map { try String(contentsOf: root.appendingPathComponent($0), encoding: .utf8) }
            .joined(separator: "\n")

        var coreCount = 0
        var shellCount = 0
        var streamCount = 0
        var unsubCount = 0

        for entry in entries {
            let owner = entry["owner"]?.stringValue ?? ""
            let swiftMethod = entry["swiftMethod"]?.stringValue ?? ""
            let cSymbol = entry["cSymbol"]?.stringValue

            if let sym = cSymbol {
                XCTAssertTrue(header.contains(sym), "Header missing C symbol \(sym)")
            }

            switch owner {
            case "core":
                coreCount += 1
                XCTAssertTrue(
                    swiftAPI.contains("func \(swiftMethod)("),
                    "PicoCoreClient+API.swift missing core method \(swiftMethod)"
                )
            case "stream":
                streamCount += 1
                XCTAssertTrue(
                    swiftClient.contains("func \(swiftMethod)("),
                    "PicoCoreClient.swift missing stream method \(swiftMethod)"
                )
            case "unsubscribe":
                unsubCount += 1
                XCTAssertTrue(
                    swiftClient.contains("func \(swiftMethod)("),
                    "PicoCoreClient.swift missing unsubscribe method \(swiftMethod)"
                )
            case "shell":
                shellCount += 1
                let methodOnly = swiftMethod.split(separator: ".").last.map(String.init) ?? swiftMethod
                XCTAssertTrue(
                    swiftShellCombined.contains("func \(methodOnly)("),
                    "Shell controllers missing shell method \(swiftMethod)"
                )
            default:
                XCTFail("Unexpected owner: \(owner)")
            }
        }

        XCTAssertEqual(coreCount, 76)
        XCTAssertEqual(shellCount, 6)
        XCTAssertEqual(streamCount, 3)
        XCTAssertEqual(unsubCount, 1)
    }
}
