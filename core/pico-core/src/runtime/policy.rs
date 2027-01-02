use crate::core_manager::storage;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// M1 Milestone Gate: real `SMAppService` login-item registration and legacy migration
/// are deferred to M5 release verification. Keeping this false ensures even un-overridden
/// M1 Release builds never mutate the user's real Login Items.
pub const REAL_LOGIN_ITEM_RELEASE_GATE: bool = false;

/// Process-wide defense-in-depth latch: once an isolated policy is resolved in
/// this process (or in debug / test builds / `PICO_DATA_DIR`), real OS writes
/// are unconditionally blocked.
static PROCESS_ISOLATED: AtomicBool = AtomicBool::new(false);

pub fn mark_process_isolated() {
    PROCESS_ISOLATED.store(true, Ordering::SeqCst);
}

pub fn is_isolated_process() -> bool {
    cfg!(test)
        || cfg!(debug_assertions)
        || PROCESS_ISOLATED.load(Ordering::SeqCst)
        || std::env::var_os("PICO_DATA_DIR").is_some()
}

#[derive(Debug, Clone)]
pub struct RuntimePolicyInput {
    pub production_root: PathBuf,
    pub env_data_dir: Option<PathBuf>,
    pub ffi_data_dir: Option<PathBuf>,
    pub is_debug: bool,
    pub is_test: bool,
    pub is_dev_host: bool,
}

impl RuntimePolicyInput {
    pub fn from_host(
        production_root: PathBuf,
        ffi_data_dir: Option<PathBuf>,
        is_dev_host: bool,
    ) -> Self {
        Self {
            production_root,
            env_data_dir: std::env::var_os("PICO_DATA_DIR").map(PathBuf::from),
            ffi_data_dir,
            is_debug: cfg!(debug_assertions),
            is_test: cfg!(test),
            is_dev_host,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeCapabilities {
    pub isolated: bool,
    pub simulated_sysproxy: bool,
    pub simulated_tun: bool,
    pub allow_login_item: bool,
    pub allow_auto_update: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuntimePolicy {
    pub data_root: PathBuf,
    pub capabilities: RuntimeCapabilities,
}

fn non_empty_override(opt: Option<PathBuf>) -> Result<Option<PathBuf>, String> {
    match opt {
        None => Ok(None),
        Some(p) if p.as_os_str().is_empty() => Err("unsafe_data_directory".into()),
        Some(p) => Ok(Some(p)),
    }
}

fn paths_equivalent(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

impl RuntimePolicy {
    /// Resolve runtime policy once at startup and acquire the exclusive directory lock.
    /// Never falls back to `production_root` on invalid or conflicting overrides.
    pub fn resolve_and_lock(input: RuntimePolicyInput) -> Result<(Self, File), String> {
        if input.production_root.as_os_str().is_empty() || !input.production_root.is_absolute() {
            return Err("unsafe_data_directory".into());
        }
        let env_dir = non_empty_override(input.env_data_dir)?;
        let ffi_dir = non_empty_override(input.ffi_data_dir)?;

        let requested = match (env_dir, ffi_dir) {
            (Some(a), Some(b)) => {
                if !paths_equivalent(&a, &b) {
                    return Err("unsafe_data_directory".into());
                }
                Some(a)
            }
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };

        let must_isolate =
            input.is_debug || input.is_test || input.is_dev_host || requested.is_some();

        if must_isolate && requested.is_none() {
            return Err("use_make_dev_isolated".into());
        }

        let reason = if !must_isolate {
            "production"
        } else if input.is_test {
            "test"
        } else if input.is_debug {
            "debug"
        } else if input.is_dev_host {
            "dev_host"
        } else if std::env::var_os("PICO_DATA_DIR").is_some() {
            "env_override"
        } else {
            "ffi_override"
        };

        let (data_root, lock) =
            storage::lock_root_with_policy(&input.production_root, requested, must_isolate)?;

        if must_isolate {
            mark_process_isolated();
        }

        let policy = Self {
            data_root,
            capabilities: RuntimeCapabilities {
                isolated: must_isolate,
                simulated_sysproxy: must_isolate,
                simulated_tun: must_isolate,
                allow_login_item: !must_isolate && REAL_LOGIN_ITEM_RELEASE_GATE,
                allow_auto_update: !must_isolate,
                reason: reason.to_string(),
            },
        };
        Ok((policy, lock))
    }

    /// Pure policy decision helper for unit-testing production selection without
    /// touching real OS paths or acquiring locks.
    #[cfg(test)]
    pub(crate) fn preview_decision(
        input: &RuntimePolicyInput,
    ) -> Result<RuntimeCapabilities, String> {
        let env_dir = non_empty_override(input.env_data_dir.clone())?;
        let ffi_dir = non_empty_override(input.ffi_data_dir.clone())?;
        let requested = match (env_dir, ffi_dir) {
            (Some(a), Some(b)) if a != b => return Err("unsafe_data_directory".into()),
            (Some(a), _) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let isolated = input.is_debug || input.is_test || input.is_dev_host || requested.is_some();
        if isolated && requested.is_none() {
            return Err("use_make_dev_isolated".into());
        }
        Ok(RuntimeCapabilities {
            isolated,
            simulated_sysproxy: isolated,
            simulated_tun: isolated,
            allow_login_item: !isolated && REAL_LOGIN_ITEM_RELEASE_GATE,
            allow_auto_update: !isolated,
            reason: if isolated { "isolated" } else { "production" }.into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn isolation_matrix_enforces_strict_separation() {
        let prod = tempfile::tempdir().unwrap();
        let dev = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();

        // 1. Debug without dir -> reject
        let err = RuntimePolicy::resolve_and_lock(RuntimePolicyInput {
            production_root: prod.path().to_path_buf(),
            env_data_dir: None,
            ffi_data_dir: None,
            is_debug: true,
            is_test: false,
            is_dev_host: false,
        })
        .unwrap_err();
        assert_eq!(err, "use_make_dev_isolated");

        // 2. Empty override rejected
        let err = RuntimePolicy::resolve_and_lock(RuntimePolicyInput {
            production_root: prod.path().to_path_buf(),
            env_data_dir: Some(PathBuf::from("")),
            ffi_data_dir: None,
            is_debug: false,
            is_test: true,
            is_dev_host: false,
        })
        .unwrap_err();
        assert_eq!(err, "unsafe_data_directory");

        // 3. Conflicting env and FFI overrides rejected
        let err = RuntimePolicy::resolve_and_lock(RuntimePolicyInput {
            production_root: prod.path().to_path_buf(),
            env_data_dir: Some(dev.path().to_path_buf()),
            ffi_data_dir: Some(other.path().to_path_buf()),
            is_debug: false,
            is_test: false,
            is_dev_host: false,
        })
        .unwrap_err();
        assert_eq!(err, "unsafe_data_directory");

        // 4. Relative path and parent traversal rejected
        for bad in [PathBuf::from("relative/dir"), dev.path().join("../escape")] {
            let err = RuntimePolicy::resolve_and_lock(RuntimePolicyInput {
                production_root: prod.path().to_path_buf(),
                env_data_dir: Some(bad),
                ffi_data_dir: None,
                is_debug: false,
                is_test: false,
                is_dev_host: false,
            })
            .unwrap_err();
            assert_eq!(err, "unsafe_data_directory");
        }

        // 5. Symlink alias pointing into production rejected
        let alias = other.path().join("alias-to-prod");
        symlink(prod.path(), &alias).unwrap();
        let err = RuntimePolicy::resolve_and_lock(RuntimePolicyInput {
            production_root: prod.path().to_path_buf(),
            env_data_dir: Some(alias.join("child")),
            ffi_data_dir: None,
            is_debug: false,
            is_test: false,
            is_dev_host: false,
        })
        .unwrap_err();
        assert_eq!(err, "unsafe_data_directory");

        // 6. Release + FFI override -> isolated & simulated, second open -> instance_busy
        let iso_dir = dev.path().join("iso-release");
        let (policy, _lock) = RuntimePolicy::resolve_and_lock(RuntimePolicyInput {
            production_root: prod.path().to_path_buf(),
            env_data_dir: None,
            ffi_data_dir: Some(iso_dir.clone()),
            is_debug: false,
            is_test: false,
            is_dev_host: false,
        })
        .unwrap();
        assert!(policy.capabilities.isolated);
        assert!(policy.capabilities.simulated_sysproxy);
        assert!(policy.capabilities.simulated_tun);
        assert!(!policy.capabilities.allow_login_item);
        assert!(!policy.capabilities.allow_auto_update);

        let busy = RuntimePolicy::resolve_and_lock(RuntimePolicyInput {
            production_root: prod.path().to_path_buf(),
            env_data_dir: Some(iso_dir),
            ffi_data_dir: None,
            is_debug: false,
            is_test: false,
            is_dev_host: false,
        })
        .unwrap_err();
        assert_eq!(busy, "instance_busy");

        // 7. Release production decision (preview only, no real write)
        let prod_caps = RuntimePolicy::preview_decision(&RuntimePolicyInput {
            production_root: prod.path().to_path_buf(),
            env_data_dir: None,
            ffi_data_dir: None,
            is_debug: false,
            is_test: false,
            is_dev_host: false,
        })
        .unwrap();
        assert!(!prod_caps.isolated);
        assert!(!prod_caps.simulated_sysproxy);
        assert!(!prod_caps.simulated_tun);
        assert_eq!(prod_caps.allow_login_item, REAL_LOGIN_ITEM_RELEASE_GATE);
        assert!(prod_caps.allow_auto_update);
    }
}
