import AppKit
import CPicoFFI
import Foundation
import PicoCoreKit

// 1. Highest priority entrypoint: isolated profile JS script worker.
//    Must execute BEFORE creating NSApplication, windows, menus, locks, or background tasks,
//    even when `--silent` is also present in argv.
let picoLaunchArgs = AppLaunchArguments.parse()
if picoLaunchArgs.isScriptWorker {
    let rc = pico_run_script_worker_stdio()
    exit(rc)
}

// 2. Read-only ABI version preflight before starting the AppKit runtime.
do {
    try PicoCoreClient.verifyABI()
} catch let err as PicoFFIError {
    let msgZh = err.localizedMessage(language: "zh")
    let msgEn = err.localizedMessage(language: "en")
    FileHandle.standardError.write(Data("[Pico] \(msgEn)\n[Pico] \(msgZh)\n".utf8))
    exit(2)
}

// 3. Normal / --silent native macOS application entrypoint.
let app = NSApplication.shared
let delegate = AppDelegate(launchArgs: picoLaunchArgs)
app.delegate = delegate
app.run()
