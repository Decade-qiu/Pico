fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let mut build = cc::Build::new();
        for (path, feature) in [
            ("src/system_monitor/native.m", None),
            (
                "src/system_monitor/sensors.m",
                Some("CARGO_FEATURE_HARDWARE_SENSORS"),
            ),
            (
                "src/system_monitor/status.m",
                Some("CARGO_FEATURE_NATIVE_METRICS"),
            ),
            ("src/macos/about.m", None),
            ("src/macos/titlebar.m", None),
        ] {
            if feature.is_some_and(|name| std::env::var_os(name).is_none()) {
                continue;
            }
            println!("cargo:rerun-if-changed={path}");
            build.file(path);
        }
        build
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .compile("pico_monitor");
        for framework in ["AppKit", "Foundation", "IOKit", "SystemConfiguration"] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
    tauri_build::build()
}
