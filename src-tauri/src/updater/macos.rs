//! Tauri verifies the archive AND its signed version. Stage the app separately
//! so macOS can verify its code before shutdown. Use only a same-volume swap:
//! no elevated installer, no period with a missing app, no network on quit.
use super::{release, Error, Result};
use crate::{core_manager::geo, sysproxy_mgr::is_isolated_runtime};
use flate2::read::GzDecoder;
use std::{
    ffi::CString,
    fs,
    io::{self, Read},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
    process::Command,
};
use tauri::AppHandle;
use tauri_plugin_updater::UpdaterExt;
use tempfile::TempDir;

fn io_error(e: io::Error) -> Error {
    match e.raw_os_error() {
        Some(libc::ENOSPC | libc::EDQUOT) => Error::Space,
        Some(libc::EACCES | libc::EPERM | libc::EROFS) => Error::Permission,
        _ => Error::Install,
    }
}

fn bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let root = exe.ancestors().nth(3)?;
    (root.extension()? == "app" && exe == root.join("Contents/MacOS/pico")).then(|| root.into())
}

pub fn supported(app: &AppHandle<impl tauri::Runtime>) -> bool {
    !is_isolated_runtime()
        && bundle().is_some()
        && app
            .config()
            .plugins
            .0
            .get("updater")
            .and_then(|v| v["pubkey"].as_str())
            .is_some_and(|key| !key.trim().is_empty())
}

pub async fn download(
    app: &AppHandle<impl tauri::Runtime>,
    client: &reqwest::Client,
    release: release::Release,
    mut progress: impl FnMut(u64, u64),
) -> Result<Staged> {
    if !supported(app) {
        return Err(Error::Permission);
    }
    let target = format!("darwin-{}", std::env::consts::ARCH);
    let asset = &release.manifest["platforms"][&target];
    let size = asset["size"].as_u64().ok_or(Error::Architecture)?;
    let url = asset["url"].as_str().ok_or(Error::Manifest)?.to_owned();
    let update = app
        .updater_builder()
        .target(target)
        .endpoints(vec![release::MANIFEST.parse().unwrap()])
        .map_err(|_| Error::Manifest)?
        .build()
        .map_err(|_| Error::Manifest)?
        .restore_update(release.manifest)
        .map_err(|_| Error::Manifest)?
        .ok_or(Error::Manifest)?;
    if update.download_url.as_str() != url || update.version != release.version {
        return Err(Error::Manifest);
    }
    let current = bundle().ok_or(Error::Permission)?;
    let identity = identity(&current)?;
    let bytes = release::fetch(client, &url, Some(size), |n| progress(n, size)).await?;
    tokio::task::spawn_blocking(move || {
        update.verify(&bytes).map_err(|_| Error::Signature)?;
        let parent = current.parent().ok_or(Error::Permission)?;
        let dir = tempfile::Builder::new()
            .prefix(".pico-update-")
            .tempdir_in(parent)
            .map_err(io_error)?;
        unpack(&bytes, dir.path())?;
        let signed = verify_bundle(&dir.path().join("Pico.app"), &release.version)?;
        Ok(Staged {
            dir,
            current,
            identity,
            signed,
            version: release.version,
        })
    })
    .await
    .map_err(|_| Error::Install)?
}

fn unpack(bytes: &[u8], dest: &Path) -> Result<()> {
    let mut archive = tar::Archive::new(GzDecoder::new(bytes));
    let mut remaining = 512 * 1024 * 1024u64;
    for (index, entry) in archive.entries().map_err(io_error)?.enumerate() {
        let mut entry = entry.map_err(io_error)?;
        let path = entry.path().map_err(io_error)?;
        let kind = entry.header().entry_type();
        if index >= 2048
            || !(kind.is_dir() || kind.is_file())
            || !path.starts_with("Pico.app")
            || !path.components().all(|c| matches!(c, Component::Normal(_)))
        {
            return Err(Error::Install);
        }
        remaining = remaining.checked_sub(entry.size()).ok_or(Error::Install)?;
        if !entry.unpack_in(dest).map_err(io_error)? {
            return Err(Error::Install);
        }
    }
    Ok(())
}

fn check_arch(path: &Path) -> Result<()> {
    let mut header = [0u8; 8];
    fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut header))
        .map_err(|_| Error::Architecture)?;
    // Both the CLI and Mihomo ship thin, little-endian 64-bit Mach-O files.
    let cpu = if cfg!(target_arch = "aarch64") {
        0x0100000cu32
    } else {
        0x01000007
    };
    if header[..4] != 0xfeedfacfu32.to_le_bytes() || header[4..] != cpu.to_le_bytes() {
        return Err(Error::Architecture);
    }
    Ok(())
}

fn verify_bundle(root: &Path, version: &str) -> Result<String> {
    let contents = root.join("Contents");
    let info: plist::Dictionary =
        plist::from_file(contents.join("Info.plist")).map_err(|_| Error::Install)?;
    for (key, expected) in [
        ("CFBundleIdentifier", "com.qzj.pico"),
        ("CFBundleExecutable", "pico"),
        ("CFBundleShortVersionString", version),
    ] {
        if info.get(key).and_then(plist::Value::as_string) != Some(expected) {
            return Err(Error::Install);
        }
    }
    for name in ["pico", "pico-mihomo"] {
        check_arch(&contents.join("MacOS").join(name))?;
    }
    for file in geo::FILES {
        if !contents.join("Resources/geo").join(file).is_file() {
            return Err(Error::Install);
        }
    }
    let verify = Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(root)
        .output()
        .map_err(io_error)?;
    if !verify.status.success() {
        return Err(Error::CodeSignature);
    }
    let details = Command::new("/usr/bin/codesign")
        .args(["-d", "--verbose=3"])
        .arg(root)
        .output()
        .map_err(io_error)?;
    String::from_utf8_lossy(&details.stderr)
        .lines()
        .find_map(|s| s.strip_prefix("CDHash="))
        .filter(|s| details.status.success() && !s.is_empty())
        .map(str::to_owned)
        .ok_or(Error::CodeSignature)
}

fn identity(path: &Path) -> Result<(u64, u64)> {
    let m = path.symlink_metadata().map_err(io_error)?;
    if !m.is_dir() {
        return Err(Error::Permission);
    }
    Ok((m.dev(), m.ino()))
}

pub struct Staged {
    dir: TempDir,
    current: PathBuf,
    identity: (u64, u64),
    signed: String,
    version: String,
}

impl Staged {
    pub fn install(self) -> Result<()> {
        if is_isolated_runtime()
            || identity(&self.current)? != self.identity
            || bundle().as_ref() != Some(&self.current)
        {
            return Err(Error::Permission);
        }
        let next = self.dir.path().join("Pico.app");
        if verify_bundle(&next, &self.version)? != self.signed {
            return Err(Error::CodeSignature);
        }
        swap(&next, &self.current)
    }
}

fn swap(next: &Path, current: &Path) -> Result<()> {
    let path = |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(|_| Error::Install);
    let (next, current) = (path(next)?, path(current)?);
    // SAFETY: both strings live for the call. If the volume cannot exchange
    // the directories atomically, leave the current app exactly where it is.
    if unsafe { libc::renamex_np(next.as_ptr(), current.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(io_error(io::Error::last_os_error()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tauri::test::{mock_builder, mock_context, noop_assets};

    fn update(pubkey: &str, signature: &str, version: &str) -> tauri_plugin_updater::Update {
        let mut context = mock_context(noop_assets());
        context.config_mut().plugins.0.insert(
            "updater".into(),
            json!({
                "pubkey": pubkey, "requireSignedVersion": true, "endpoints": [release::MANIFEST],
            }),
        );
        let app = mock_builder()
            .plugin(tauri_plugin_updater::Builder::new().build())
            .build(context)
            .unwrap();
        let target = format!("darwin-{}", std::env::consts::ARCH);
        app.updater_builder()
            .target(&target)
            .build()
            .unwrap()
            .restore_update(json!({
                "version": version,
                "platforms": { (target): {"signature": signature, "url": release::MANIFEST} },
            }))
            .unwrap()
            .unwrap()
    }

    #[test]
    fn tauri_rejects_tampering_and_substituted_versions() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../tests/updater-fixture.json")).unwrap();
        let key = fixture["pubkey"].as_str().unwrap();
        let signature = fixture["signature"].as_str().unwrap();
        let bytes = fixture["sample"].as_str().unwrap().as_bytes();
        let good = update(key, signature, fixture["version"].as_str().unwrap());
        good.verify(bytes).unwrap();
        assert!(good.verify(&bytes[1..]).is_err());
        assert!(update(key, signature, "27.1.1").verify(bytes).is_err());
    }

    #[test]
    fn wrong_architecture_and_failed_exchange_preserve_the_current_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("old.app");
        let staged = dir.path().join("new.app");
        fs::create_dir(&current).unwrap();
        fs::write(current.join("pico"), b"old code").unwrap();
        assert_eq!(check_arch(&current.join("pico")), Err(Error::Architecture));
        assert!(swap(&staged, &current).is_err());
        assert_eq!(fs::read(current.join("pico")).unwrap(), b"old code");
        fs::create_dir(&staged).unwrap();
        fs::write(staged.join("pico"), b"new code").unwrap();
        swap(&staged, &current).unwrap();
        assert_eq!(fs::read(current.join("pico")).unwrap(), b"new code");
        assert_eq!(fs::read(staged.join("pico")).unwrap(), b"old code");
        assert_eq!(
            io_error(io::Error::from_raw_os_error(libc::ENOSPC)),
            Error::Space
        );
        assert_eq!(
            io_error(io::Error::from_raw_os_error(libc::EROFS)),
            Error::Permission
        );
    }

    #[test]
    #[ignore = "requires a Tauri-signed Pico.app.tar.gz from a release build"]
    fn signed_bundle_roundtrip() {
        let path = std::env::var("PICO_TEST_ARCHIVE").unwrap();
        let key = std::env::var("TAURI_UPDATER_PUBLIC_KEY").unwrap();
        let version = env!("CARGO_PKG_VERSION");
        let signature = fs::read_to_string(format!("{path}.sig")).unwrap();
        let bytes = fs::read(path).unwrap();
        update(key.trim(), signature.trim(), version)
            .verify(&bytes)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        unpack(&bytes, dir.path()).unwrap();
        let app = dir.path().join("Pico.app");
        verify_bundle(&app, version).unwrap();
        fs::write(app.join("Contents/Resources/LICENSE"), b"modified").unwrap();
        assert_eq!(verify_bundle(&app, version), Err(Error::CodeSignature));
    }
}
