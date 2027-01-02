#![cfg(target_os = "macos")]

pub mod api;
pub mod appearance;
pub mod collector;
pub mod config;
pub mod core_manager;
pub mod db;
pub mod discovery;
pub mod enhance;
pub mod mihomo;
pub mod profiles;
pub mod runtime;
pub mod state;
pub mod streams;
pub mod sysproxy_mgr;
pub mod system_monitor;

/// Build-time embedded identity banner linked directly into `Pico` so bundle verification
/// validates the exact embedded `pico-tun` CDHash and SHA-256 on both native and cross-arch builds.
pub const EMBEDDED_BUILD_IDENTITY: &str = concat!(
    "PICO_BUILD_IDENTITY_V1|core=",
    env!("PICO_CORE_HASH"),
    "|helper_cdhash=",
    env!("PICO_HELPER_CDHASH"),
    "|helper_sha256=",
    env!("PICO_HELPER_SHA256"),
    "|END"
);

/// Synchronously run the isolated JS script worker over stdin/stdout without
/// initializing Tokio, AppState, locks, or AppKit.
pub fn run_script_worker_stdio() {
    crate::enhance::run_worker_stdio();
}
