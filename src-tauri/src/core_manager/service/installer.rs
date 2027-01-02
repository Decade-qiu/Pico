//! Explicit administrator authorization only for service lifecycle changes.
//! No arbitrary paths, shell text, or payloads enter this module from IPC.
use super::{code, Action};
use crate::core_manager::{digest::digest, process};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::{fs, os::unix::fs::MetadataExt, process::Command};

const HELPER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pico-core-service"));
const TEMPLATE: &str = include_str!("../../../tun/com.qzj.pico.tun.plist");
const SCRIPT: &str = include_str!("../../../tun/install.sh");
const BIN: &str = "/Library/PrivilegedHelperTools/com.qzj.pico.tun";
const PLIST: &str = "/Library/LaunchDaemons/com.qzj.pico.tun.plist";
const AUTHORIZE: &str = r#"on run argv
    try
        do shell script "/usr/bin/lockf -t 30 /private/var/run/com.qzj.pico.tun.lock /bin/sh -c " & quoted form of (item 1 of argv) with administrator privileges
        return "ok"
    on error number n
        if n is -128 or n is -60006 then return "denied"
        return "failed"
    end try
end run"#;

extern "C" {
    fn pico_core_service_identity(verify: i32, app_hash: *mut u8, core_hash: *mut u8) -> i32;
    fn pico_core_service_probe() -> i32;
}

fn manifest(verify: bool) -> Result<String, &'static str> {
    let (mut app, mut core) = ([0; 41], [0; 41]);
    // SAFETY: both writable arrays have room for a 40-digit CDHash plus NUL.
    let rc =
        unsafe { pico_core_service_identity(verify.into(), app.as_mut_ptr(), core.as_mut_ptr()) };
    if rc != 0 {
        return Err(code(rc));
    }
    if verify && process::binary().is_err() {
        return Err("invalidBundle");
    }
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    if uid == 0
        || !app[..40]
            .iter()
            .chain(&core[..40])
            .all(u8::is_ascii_hexdigit)
    {
        return Err("invalidBundle");
    }
    Ok(TEMPLATE
        .replace("@APP_HASH@", &String::from_utf8_lossy(&app[..40]))
        .replace("@CORE_HASH@", &String::from_utf8_lossy(&core[..40]))
        .replace("@USER_ID@", &uid.to_string()))
}

fn absent(path: &str) -> bool {
    fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

fn intact(path: &str, expected: &[u8]) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        m.is_file()
            && m.uid() == 0
            && m.mode() & 0o022 == 0
            && m.len() == expected.len() as u64
            && fs::read(path).is_ok_and(|bytes| bytes == expected)
    })
}

fn script(plist: Option<&str>) -> String {
    let helper = if plist.is_some() { HELPER } else { &[] };
    let data = plist.unwrap_or_default().as_bytes();
    SCRIPT
        .replace(
            "@ACTION@",
            if plist.is_some() { "install" } else { "remove" },
        )
        .replace("@HELPER@", &STANDARD.encode(helper))
        .replace("@HELPER_SHA@", &digest(helper))
        .replace("@PLIST@", &STANDARD.encode(data))
        .replace("@PLIST_SHA@", &digest(data))
}

fn authorize(plist: Option<&str>) -> Result<(), &'static str> {
    if crate::sysproxy_mgr::is_isolated_runtime() {
        return Err("denied");
    }
    let output = Command::new("/usr/bin/osascript")
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .args(["-e", AUTHORIZE, &script(plist)])
        .output()
        .map_err(|_| "installFailed")?;
    match output.stdout.as_slice() {
        b"ok\n" if output.status.success() => Ok(()),
        b"denied\n" => Err("denied"),
        _ => Err("installFailed"),
    }
}

fn manage(action: Action) -> Result<&'static str, &'static str> {
    let missing = absent(BIN) && absent(PLIST);
    if action == Action::Uninstall {
        if !missing {
            authorize(None)?;
        }
        return Ok("missing");
    }
    let install = matches!(action, Action::Install | Action::Repair);
    let plist = manifest(install)?;
    if action == Action::Repair || (action == Action::Install && missing) {
        authorize(Some(&plist))?;
    } else if missing {
        return Ok("missing");
    }
    if !intact(BIN, HELPER) || !intact(PLIST, plist.as_bytes()) {
        return Ok("incompatible");
    }
    // SAFETY: synchronous authenticated XPC probe, no network changes.
    Ok(code(unsafe { pico_core_service_probe() }))
}

pub(super) fn service(action: Action) -> &'static str {
    manage(action).unwrap_or_else(|status| status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn isolated_runs_never_request_authorization() {
        assert_eq!(authorize(None), Err("denied"));
        assert_eq!(authorize(Some(TEMPLATE)), Err("denied"));
    }

    #[test]
    fn install_repair_rollback_and_uninstall_in_private_directory() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let bin = root.join(BIN.trim_start_matches('/'));
        let plist = root.join(PLIST.trim_start_matches('/'));
        let loaded = root.join("loaded");
        fs::create_dir(root.join("Library")).unwrap();
        let old = TEMPLATE
            .replace(BIN, bin.to_str().unwrap())
            .replace("@USER_ID@", "501")
            .replace("@APP_HASH@", &"a".repeat(40))
            .replace("@CORE_HASH@", &"b".repeat(40));
        let new = old.replace("501", "502");
        let run = |payload: Option<&str>, success: bool| {
            // Substitute every system mutation before running the actual transaction.
            let body = script(payload)
                .replace("=/Library/", "=\"$TEST_ROOT\"/Library/")
                .replace("/bin/launchctl", "mock_launchctl")
                .replace("chown root:wheel", "true")
                .replace(" = 0 ]", " = \"$(id -u)\" ]");
            assert!(
                !body.contains("=/Library/")
                    && !body.contains("/bin/launchctl")
                    && !body.contains("chown")
            );
            let mock = r#"
mock_launchctl() {
    case "$1" in
        print) [ -f "$TEST_ROOT/loaded" ] ;;
        enable) true ;;
        bootout) rm "$TEST_ROOT/loaded" ;;
        bootstrap)
            if [ -f "$TEST_ROOT/fail-all" ]; then return 1; fi
            if [ -f "$TEST_ROOT/fail" ]; then
                rm "$TEST_ROOT/fail"
                return 1
            fi
            cp "$3" "$TEST_ROOT/loaded" ;;
        *) exit 2 ;;
    esac
}
"#;
            let result = Command::new("/bin/sh")
                .env_clear()
                .env("TEST_ROOT", root)
                .args(["-c", &format!("{mock}\n{body}")])
                .output()
                .unwrap();
            assert_eq!(
                result.status.success(),
                success,
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        };
        run(Some(&old), true);
        assert_eq!(fs::read(&bin).unwrap(), HELPER);
        assert_eq!(fs::read_to_string(&loaded).unwrap(), old);
        fs::write(root.join("fail"), "").unwrap();
        run(Some(&new), false);
        assert_eq!(fs::read_to_string(&plist).unwrap(), old);
        assert_eq!(fs::read_to_string(&loaded).unwrap(), old);
        assert_eq!(fs::read(&bin).unwrap(), HELPER);
        // If both the upgrade and the rollback bootstrap fail, the old files
        // must survive and no staging directory should remain.
        fs::write(root.join("fail-all"), "").unwrap();
        run(Some(&new), false);
        assert!(!loaded.exists());
        assert_eq!(fs::read_to_string(&plist).unwrap(), old);
        assert_eq!(fs::read(&bin).unwrap(), HELPER);
        assert_eq!(fs::read_dir(bin.parent().unwrap()).unwrap().count(), 1);
        fs::remove_file(root.join("fail-all")).unwrap();
        run(Some(&new), true);
        assert_eq!(fs::read_to_string(&loaded).unwrap(), new);
        run(None, true);
        assert!(!bin.exists() && !plist.exists() && !loaded.exists());
        symlink(&loaded, &bin).unwrap();
        run(Some(&new), false);
        assert!(bin.is_symlink() && !loaded.exists());
    }
}
