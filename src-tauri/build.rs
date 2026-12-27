fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let mut build = cc::Build::new();
        for (file, feature) in [
            ("native", None),
            ("sensors", Some("CARGO_FEATURE_HARDWARE_SENSORS")),
            ("status", Some("CARGO_FEATURE_NATIVE_METRICS")),
        ] {
            if feature.is_some_and(|name| std::env::var_os(name).is_none()) {
                continue;
            }
            let path = format!("src/system_monitor/{file}.m");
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
