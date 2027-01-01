#[path = "src/core_manager/digest.rs"]
mod digest;

fn verify_assets() {
    let target = std::env::var("TARGET").unwrap();
    let ext = if target.contains("windows") {
        ".exe"
    } else {
        ""
    };
    let binary = format!("binaries/pico-mihomo-{target}{ext}");
    for file in [
        "../scripts/fetch-mihomo.mjs",
        "core-assets.json",
        "resources/geo",
        &binary,
    ] {
        println!("cargo:rerun-if-changed={file}");
    }
    let ok = std::process::Command::new("node")
        .args(["../scripts/fetch-mihomo.mjs", &target, "--verify"])
        .status()
        .expect("Node is required for asset verification");
    assert!(ok.success(), "Run make fetch-core TARGET={target}");
    println!("cargo:rustc-env=PICO_TEST_BINARY={binary}");
    let hash = digest::executable(std::path::Path::new(&binary)).unwrap();
    println!("cargo:rustc-env=PICO_CORE_HASH={hash}");
    // Hash only the current target's binary digest plus verified Geo assets so updating
    // another platform's binary in core-assets.json does not churn this platform's versions.
    let mut manifest_input = format!("core:{hash}\n");
    let mut geo_entries: Vec<(String, String)> = std::fs::read_dir("resources/geo")
        .expect("resources/geo directory missing")
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|ft| ft.is_file()))
        .map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let bytes = std::fs::read(e.path()).expect("read verified geo asset");
            (name, digest::digest(&bytes))
        })
        .collect();
    geo_entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, geo_hash) in geo_entries {
        manifest_input.push_str(&format!("geo:{name}:{geo_hash}\n"));
    }
    println!(
        "cargo:rustc-env=PICO_MANIFEST_HASH={}",
        digest::digest(manifest_input.as_bytes())
    );
}

fn main() {
    verify_assets();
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
            ("src/macos/webview.m", None),
            ("src/sysproxy_mgr/macos_sc.m", None),
            ("src/collector/macos_socket_pid.c", None),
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
