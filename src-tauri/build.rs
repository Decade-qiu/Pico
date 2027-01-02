#[path = "src/core_manager/digest.rs"]
mod digest;

fn verify_assets() -> String {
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
    hash
}

fn main() {
    let hash = verify_assets();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=tun");
        let mut build = cc::Build::new();
        let version = format!("\"{}\"", env!("CARGO_PKG_VERSION"));
        let hash = format!("\"{hash}\"");
        build
            .define("PICO_APP_VERSION", version.as_str())
            .define("PICO_CORE_HASH", hash.as_str());
        // Embed the verified helper in Pico. The installer never executes or
        // copies a helper from a user-writable directory as root.
        let helper = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap())
            .join("pico-core-service");
        let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
            "aarch64" => "arm64",
            "x86_64" => "x86_64",
            _ => panic!("unsupported macOS architecture"),
        };
        let compiled = std::process::Command::new("xcrun")
            .args([
                "--sdk",
                "macosx",
                "clang",
                "-arch",
                arch,
                "-mmacosx-version-min=14.4",
            ])
            .arg(format!("-DPICO_APP_VERSION={version}"))
            .arg(format!("-DPICO_CORE_HASH={hash}"))
            .args([
                "-fobjc-arc",
                "-fblocks",
                "-Wall",
                "-Werror",
                "-O2",
                "-framework",
                "Foundation",
                "-framework",
                "SystemConfiguration",
                "-framework",
                "Security",
                "-Wl,-sectcreate,__TEXT,__info_plist,tun/Info.plist",
                "tun/daemon.m",
                "-o",
            ])
            .arg(&helper)
            .status()
            .expect("compile macOS core service");
        assert!(compiled.success(), "core service build failed");
        let signed = std::process::Command::new("/usr/bin/codesign")
            .args([
                "--force",
                "--sign",
                "-",
                "--options",
                "runtime",
                "--identifier",
                "com.qzj.pico.tun",
            ])
            .arg(&helper)
            .status()
            .expect("sign core helper");
        assert!(signed.success(), "core helper signing failed");
        let signature = std::process::Command::new("/usr/bin/codesign")
            .args(["-dv", "--verbose=3"])
            .arg(&helper)
            .output()
            .expect("inspect core service signature");
        assert!(signature.status.success());
        let info = String::from_utf8_lossy(&signature.stderr);
        let hash = info
            .lines()
            .find_map(|line| line.strip_prefix("CDHash="))
            .filter(|h| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            .expect("missing core helper CDHash");
        build.define("PICO_HELPER_CDHASH", format!("\"{hash}\"").as_str());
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
            ("tun/client.m", None),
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
        // rustc links with -nodefaultlibs. Objective-C @available needs
        // clang's deployment-target runtime on macOS builds.
        let resource = build
            .get_compiler()
            .to_command()
            .arg("-print-resource-dir")
            .output()
            .expect("locate clang runtime");
        assert!(resource.status.success());
        println!(
            "cargo:rustc-link-search=native={}/lib/darwin",
            String::from_utf8_lossy(&resource.stdout).trim()
        );
        println!("cargo:rustc-link-lib=static=clang_rt.osx");
        for framework in [
            "AppKit",
            "Foundation",
            "IOKit",
            "SystemConfiguration",
            "Security",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
    tauri_build::build()
}
