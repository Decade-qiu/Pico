use super::{digest::digest, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

#[cfg(windows)]
pub(super) fn current_sid() -> Result<String> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LocalFree},
        Security::{
            Authorization::ConvertSidToStringSidW, GetTokenInformation, TokenUser, TOKEN_QUERY,
            TOKEN_USER,
        },
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    // SAFETY: handles and allocated SID strings are freed after copying. The
    // token buffer is pointer-aligned and validated by GetTokenInformation.
    let sid = unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err("permissions".into());
        }
        let mut storage = [0usize; 128];
        let mut size = 0;
        let ok = GetTokenInformation(
            token,
            TokenUser,
            storage.as_mut_ptr().cast(),
            std::mem::size_of_val(&storage) as u32,
            &mut size,
        );
        CloseHandle(token);
        if ok == 0 {
            return Err("permissions".into());
        }
        let mut ptr = std::ptr::null_mut();
        if ConvertSidToStringSidW(
            (*(storage.as_ptr().cast::<TOKEN_USER>())).User.Sid,
            &mut ptr,
        ) == 0
        {
            return Err("permissions".into());
        }
        let mut len = 0;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
        LocalFree(ptr.cast());
        s
    };
    Ok(sid)
}

#[cfg(windows)]
fn private_acl(path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            SetFileSecurityW, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
        },
    };
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let acl: Vec<u16> = format!("D:P(A;OICI;FA;;;{})", current_sid()?)
        .encode_utf16()
        .chain([0])
        .collect();
    // SAFETY: both strings are NUL terminated. The security descriptor is
    // allocated by Windows and freed after the synchronous SetFileSecurityW.
    unsafe {
        let mut sd = std::ptr::null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            acl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err("permissions".into());
        }
        let ok = SetFileSecurityW(
            name.as_ptr(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            sd,
        );
        LocalFree(sd.cast());
        if ok == 0 {
            return Err("permissions".into());
        }
    }
    Ok(())
}

pub fn private_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    let created = {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)
    };
    #[cfg(not(unix))]
    let created = fs::create_dir(path);
    if let Err(e) = created {
        if e.kind() != std::io::ErrorKind::AlreadyExists {
            return Err("storage".into());
        }
    }
    check(path, true)?;
    #[cfg(windows)]
    private_acl(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|_| "permissions")?;
    }
    Ok(())
}

pub fn check(path: &Path, dir: bool) -> Result<()> {
    let info = path.symlink_metadata().map_err(|_| "missing_file")?;
    if !(if dir { info.is_dir() } else { info.is_file() }) {
        return Err("unsafe_path".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid takes no pointers and has no preconditions.
        if info.uid() != unsafe { libc::geteuid() } || (!dir && info.nlink() != 1) {
            return Err("permissions".into());
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if info.file_attributes() & 0x400 != 0 {
            return Err("unsafe_path".into());
        }
    }
    Ok(())
}

pub struct InstanceLock(parking_lot::Mutex<Option<File>>);

impl InstanceLock {
    pub fn new(file: File) -> Self {
        Self(parking_lot::Mutex::new(Some(file)))
    }

    pub fn release(&self) {
        let _ = self.0.lock().take();
    }
}

pub fn lock_root(production: &Path, requested: Option<PathBuf>) -> Result<(PathBuf, File)> {
    let path = match requested {
        Some(path) => {
            // Check the nearest existing ancestor before creating anything.
            // A symlink may point at production even if the leaf is missing.
            if !path.is_absolute()
                || path.starts_with(production)
                || path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
                || production.canonicalize().is_ok_and(|prod| {
                    path.ancestors()
                        .find_map(|a| a.canonicalize().ok())
                        .is_some_and(|base| base.starts_with(&prod))
                })
                || path.parent().is_none()
            {
                return Err("unsafe_data_directory".into());
            }
            path
        }
        None if cfg!(debug_assertions) => return Err("use_make_dev_isolated".into()),
        None => production.to_owned(),
    };
    fs::create_dir_all(&path).map_err(|_| "storage")?;
    check(&path, true)?;
    let root = path.canonicalize().map_err(|_| "storage")?;
    if path != production && production.canonicalize().is_ok_and(|p| root.starts_with(p)) {
        return Err("unsafe_data_directory".into());
    }
    if path != production
        && (std::env::current_dir().is_ok_and(|cwd| cwd.starts_with(&root))
            || std::env::temp_dir()
                .canonicalize()
                .is_ok_and(|temp| temp.starts_with(&root))
            || production.starts_with(&root))
    {
        return Err("unsafe_data_directory".into());
    }
    for dir in ["data", "icons", "recovery", "profiles", "mihomo", "staging"] {
        let item = root.join(dir);
        if item.symlink_metadata().is_ok() {
            check(&item, true)?;
        }
    }
    for file in ["data/local.db", "data/local.db-shm", "data/local.db-wal"] {
        let item = root.join(file);
        if item.symlink_metadata().is_ok() {
            check(&item, false)?;
        }
    }
    let name = root.join("pico.lock");
    if name.symlink_metadata().is_ok() {
        check(&name, false)?;
    }
    let mut opts = File::options();
    opts.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let lock = opts.open(name).map_err(|_| "storage")?;
    lock.try_lock().map_err(|_| "instance_busy")?;
    private_dir(&root)?;
    Ok((root, lock))
}

pub fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or("unsafe_path")?;
    check(parent, true)?;
    if path.symlink_metadata().is_ok() {
        check(path, false)?
    }
    let mut f = tempfile::NamedTempFile::new_in(parent).map_err(|_| "storage")?;
    f.write_all(bytes)
        .and_then(|_| f.as_file().sync_all())
        .map_err(|_| "storage")?;
    f.persist(path).map_err(|_| "storage")?;
    #[cfg(unix)]
    File::open(parent)
        .and_then(|d| d.sync_all())
        .map_err(|_| "storage")?;
    Ok(())
}
pub fn save(path: &Path, data: &impl Serialize) -> Result<()> {
    atomic(
        path,
        &serde_json::to_vec_pretty(data).map_err(|_| "storage")?,
    )
}

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
pub struct Index {
    pub serial: u64,
    pub draft: Option<Draft>,
    pub active: Option<Version>,
    pub previous: Option<Version>,
}
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub id: String,
    pub source: String,
    pub nodes: usize,
    pub groups: usize,
    pub rules: usize,
    pub providers: usize,
    pub overrides: Vec<String>,
    pub process_mode: String,
    pub issue: Option<String>,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Version {
    pub draft: Draft,
    pub id: String,
    pub yaml_hash: String,
    pub manifest: String,
    pub port: u16,
    pub mode: String,
    pub selected: std::collections::BTreeMap<String, String>,
    pub caches: Vec<Cache>,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Cache {
    pub key: String,
    pub name: String,
    pub kind: String,
    pub hash: String,
    #[serde(default)]
    pub prev_hash: Option<String>,
}
pub fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
pub fn unique_id() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("OS randomness unavailable");
    digest(&bytes)
}
impl Index {
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join("profiles.yaml");
        if !path.try_exists().map_err(|_| "storage")? && !path.is_symlink() {
            return Ok(Self::default());
        }
        check(&path, false)?;
        let value: Self = serde_json::from_slice(&fs::read(path).map_err(|_| "storage")?)
            .map_err(|_| "index_invalid")?;
        if value.draft.as_ref().is_some_and(|d| !valid_id(&d.id))
            || [&value.active, &value.previous]
                .into_iter()
                .flatten()
                .any(|v| {
                    !valid_id(&v.id)
                        || !valid_id(&v.draft.id)
                        || v.caches.iter().any(|c| !valid_id(&c.key))
                })
        {
            return Err("index_invalid".into());
        }
        Ok(value)
    }
    pub fn commit(&mut self, root: &Path) -> Result<()> {
        self.serial = self.serial.checked_add(1).ok_or("index_invalid")?;
        let path = root.join("profiles.yaml");
        // JSON is a YAML subset. The rename is the only commit point, even
        // if syncing the directory or deleting the journal is interrupted.
        let bytes = serde_json::to_vec_pretty(self).map_err(|_| "storage")?;
        if let Err(e) = atomic(&path, &bytes) {
            if !fs::read(path).is_ok_and(|disk| disk == bytes) {
                return Err(e);
            }
        }
        Ok(())
    }
    pub fn gc(&self, root: &Path) {
        if root.join("recovery/pending").exists() {
            return;
        }
        let versions = [self.active.as_ref(), self.previous.as_ref()];
        let mut keep = std::collections::HashSet::new();
        if let Some(d) = &self.draft {
            keep.insert(d.id.clone());
        }
        for v in versions.into_iter().flatten() {
            keep.insert(v.draft.id.clone());
            keep.insert(v.id.clone());
        }
        let catalog_ok = match crate::profiles::Catalog::load(root) {
            Ok(catalog) => {
                for item in &catalog.items {
                    keep.insert(item.uid.clone());
                }
                true
            }
            // A missing catalog already loads as empty. For every other read
            // failure, keep profile data until we can verify its ownership.
            Err(_) => false,
        };
        for name in ["profiles", "mihomo/revisions", "mihomo/providers"] {
            if name == "profiles" && !catalog_ok {
                continue;
            }
            let dir = root.join(name);
            if check(&dir, true).is_err() {
                continue;
            }
            if let Ok(entries) = fs::read_dir(dir) {
                for item in entries.flatten() {
                    let id = item.file_name().to_string_lossy().into_owned();
                    if id == "global" {
                        continue;
                    }
                    if valid_id(&id) && !keep.contains(&id) && check(&item.path(), true).is_ok() {
                        let _ = fs::remove_dir_all(item.path());
                    }
                }
            }
        }
        self.prune_cache_snapshots(root);
    }

    /// Prune obsolete hash-addressed provider snapshots within retained revisions, always keeping
    /// the current and previous verified snapshots (and skipping while `recovery/pending` exists).
    pub fn prune_cache_snapshots(&self, root: &Path) {
        if root.join("recovery/pending").exists() {
            return;
        }
        for v in [self.active.as_ref(), self.previous.as_ref()]
            .into_iter()
            .flatten()
        {
            let rev_dir = root.join("mihomo/revisions").join(&v.id);
            if check(&rev_dir, true).is_err() {
                continue;
            }
            let mut keep_files = std::collections::HashSet::new();
            keep_files.insert("runtime.yaml".to_string());
            for c in &v.caches {
                if !c.hash.is_empty() {
                    let cur_name = format!("{}.{}", c.key, &c.hash[..c.hash.len().min(16)]);
                    if rev_dir.join(&cur_name).exists() {
                        keep_files.insert(cur_name);
                    } else {
                        keep_files.insert(c.key.clone());
                    }
                }
                if let Some(prev) = c.prev_hash.as_deref().filter(|h| !h.is_empty()) {
                    let prev_name = format!("{}.{}", c.key, &prev[..prev.len().min(16)]);
                    if rev_dir.join(&prev_name).exists() {
                        keep_files.insert(prev_name);
                    } else {
                        keep_files.insert(c.key.clone());
                    }
                }
            }
            if let Ok(entries) = fs::read_dir(&rev_dir) {
                for item in entries.flatten() {
                    let name = item.file_name().to_string_lossy().into_owned();
                    if keep_files.contains(&name) {
                        continue;
                    }
                    let is_cache_snapshot = v
                        .caches
                        .iter()
                        .any(|c| name == c.key || name.starts_with(&format!("{}.", c.key)));
                    if is_cache_snapshot && check(&item.path(), false).is_ok() {
                        let _ = fs::remove_file(item.path());
                    }
                }
            }
        }
    }
}

pub fn init_dirs(root: &Path) -> Result<()> {
    for name in [
        "profiles",
        "profiles/global",
        "staging",
        "recovery",
        "mihomo",
        "mihomo/revisions",
        "mihomo/providers",
    ] {
        private_dir(&root.join(name))?;
    }
    Ok(())
}
pub fn runtime(home: &Path, id: &str) -> PathBuf {
    home.join("revisions").join(id).join("runtime.yaml")
}
pub fn checked_bytes(path: &Path, hash: &str) -> Result<Vec<u8>> {
    check(path, false)?;
    let bytes = fs::read(path).map_err(|_| "missing_file")?;
    if digest(&bytes) != hash {
        return Err("modified_file".into());
    }
    Ok(bytes)
}
