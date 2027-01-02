#[path = "src/core_manager/digest.rs"]
mod digest;

use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    manifest_dir
        .parent()
        .expect("pico-core must live inside core/ workspace")
        .to_path_buf()
}

fn verify_assets(core_root: &Path) -> String {
    let target = std::env::var("TARGET").unwrap();
    assert!(
        matches!(
            target.as_str(),
            "aarch64-apple-darwin" | "x86_64-apple-darwin"
        ),
        "Unsupported target '{target}'. Pico supports macOS arm64 and x86_64 only."
    );
    let repo_root = core_root
        .parent()
        .expect("core/ must live inside repository root");
    let fetch_script = repo_root.join("scripts/fetch-mihomo.py");
    let binary_rel = format!("binaries/pico-mihomo-{target}");
    let binary = core_root.join(&binary_rel);
    let geo_dir = core_root.join("resources/geo");
    let manifest = core_root.join("core-assets.json");

    for path in [&fetch_script, &manifest, &geo_dir, &binary] {
        println!("cargo:rerun-if-changed={}", path.display());
    }

    let ok = std::process::Command::new("/usr/bin/python3")
        .arg(&fetch_script)
        .arg(&target)
        .arg("--verify")
        .arg("--core-dir")
        .arg(core_root)
        .status()
        .expect("python3 is required for macOS asset verification");
    assert!(ok.success(), "Run make fetch-core TARGET={target}");

    println!("cargo:rustc-env=PICO_TEST_BINARY=../{binary_rel}");
    let hash = digest::executable(&binary).expect("digest verified Mihomo binary");
    println!("cargo:rustc-env=PICO_CORE_HASH={hash}");

    let mut manifest_input = format!("core:{hash}\n");
    let mut geo_entries: Vec<(String, String)> = std::fs::read_dir(&geo_dir)
        .expect("core/resources/geo directory missing")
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
    let core_root = workspace_root();
    let hash = verify_assets(&core_root);

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    assert_eq!(
        target_os, "macos",
        "pico-core native build targets macOS 14.4+ only"
    );

    let tun_dir = core_root.join("tun");
    println!("cargo:rerun-if-changed={}", tun_dir.display());
    println!("cargo:rerun-if-env-changed=PICO_HELPER_SIGN_IDENTITY");

    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        other => panic!("unsupported macOS architecture: {other}"),
    };

    let version = format!("\"{}\"", env!("CARGO_PKG_VERSION"));
    let hash_macro = format!("\"{hash}\"");

    // Compile and sign the target-architecture privileged TUN helper before embedding
    // its bytes and CDHash into the client library.
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let helper = out_dir.join("pico-tun");
    let info_plist = tun_dir.join("Info.plist");
    let daemon_src = tun_dir.join("daemon.m");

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
        .arg(format!("-DPICO_CORE_HASH={hash_macro}"))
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
            "-Wl,-sectcreate,__TEXT,__info_plist",
        ])
        .arg(&info_plist)
        .arg(&daemon_src)
        .arg("-o")
        .arg(&helper)
        .status()
        .expect("compile macOS TUN service");
    assert!(compiled.success(), "TUN service build failed for {arch}");

    let sign_identity =
        std::env::var("PICO_HELPER_SIGN_IDENTITY").unwrap_or_else(|_| "-".to_string());
    let signed = std::process::Command::new("/usr/bin/codesign")
        .args([
            "--force",
            "--sign",
            &sign_identity,
            "--options",
            "runtime",
            "--identifier",
            "com.qzj.pico.tun",
        ])
        .arg(&helper)
        .status()
        .expect("sign TUN helper");
    assert!(signed.success(), "TUN helper signing failed for {arch}");

    let signature = std::process::Command::new("/usr/bin/codesign")
        .args(["-dv", "--verbose=3"])
        .arg(&helper)
        .output()
        .expect("inspect TUN signature");
    assert!(signature.status.success());
    let info = String::from_utf8_lossy(&signature.stderr);
    let cdhash = info
        .lines()
        .find_map(|line| line.strip_prefix("CDHash="))
        .filter(|h| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .expect("missing TUN helper CDHash")
        .to_string();
    let helper_bytes = std::fs::read(&helper).expect("read signed TUN helper");
    let helper_sha256 = digest::digest(&helper_bytes);
    println!("cargo:rustc-env=PICO_HELPER_CDHASH={cdhash}");
    println!("cargo:rustc-env=PICO_HELPER_SHA256={helper_sha256}");

    let mut build = cc::Build::new();
    build
        .flag("-mmacosx-version-min=14.4")
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .include(&tun_dir)
        .define("PICO_APP_VERSION", version.as_str())
        .define("PICO_CORE_HASH", hash_macro.as_str())
        .define("PICO_HELPER_CDHASH", format!("\"{cdhash}\"").as_str());

    let client_m = tun_dir.join("client.m");
    let native_sources: Vec<(PathBuf, Option<&str>)> = vec![
        (PathBuf::from("src/system_monitor/native.m"), None),
        (
            PathBuf::from("src/system_monitor/sensors.m"),
            Some("CARGO_FEATURE_HARDWARE_SENSORS"),
        ),
        (client_m, None),
        (PathBuf::from("src/sysproxy_mgr/macos_sc.m"), None),
        (PathBuf::from("src/collector/macos_socket_pid.c"), None),
    ];

    for (path, feature) in native_sources {
        if feature.is_some_and(|name| std::env::var_os(name).is_none()) {
            continue;
        }
        println!("cargo:rerun-if-changed={}", path.display());
        build.file(&path);
    }
    build.compile("pico_monitor");

    // Link clang_rt.osx for Objective-C @available / runtime helpers when linking staticlib.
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
