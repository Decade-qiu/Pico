use super::{
    digest::digest,
    storage::{atomic, check, private_dir},
    Result,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const FILES: &[&str] = &["Country.mmdb", "ASN.mmdb", "geoip.dat", "geosite.dat"];
const MIN_BYTES: u64 = 1024;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeoFileState {
    pub sha256: String,
    pub source: String,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeoState {
    #[serde(default)]
    pub files: BTreeMap<String, GeoFileState>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub updated_at: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeoFileStatus {
    pub name: String,
    pub present: bool,
    pub bytes: u64,
    pub sha256: Option<String>,
    pub source: Option<String>,
    pub updated_at: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeoStatus {
    pub files: Vec<GeoFileStatus>,
    pub updated_at: Option<i64>,
    pub source: String,
    pub last_error: Option<String>,
    pub can_update: bool,
    pub changed: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct GeoSnapshot {
    files: BTreeMap<String, Vec<u8>>,
    state: GeoState,
}

fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn state_path(home: &Path) -> PathBuf {
    home.join("geo-state.json")
}

fn backup_dir(home: &Path) -> PathBuf {
    home.join("geo-backup")
}

pub fn load_state(home: &Path) -> GeoState {
    let path = state_path(home);
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn save_state(home: &Path, state: &GeoState) -> Result<()> {
    private_dir(home)?;
    atomic(
        &state_path(home),
        &serde_json::to_vec_pretty(state).map_err(|_| "storage")?,
    )
}

pub fn file_bytes(path: &Path) -> Result<Vec<u8>> {
    check(path, false)?;
    fs::read(path).map_err(|_| "geo".into())
}

pub fn file_hash(path: &Path) -> Result<String> {
    Ok(digest(&file_bytes(path)?))
}

pub fn looks_valid(path: &Path) -> bool {
    path.symlink_metadata()
        .ok()
        .is_some_and(|meta| meta.is_file() && meta.len() >= MIN_BYTES)
}

pub fn keep_updated(home: &Path, name: &str, path: &Path) -> Result<bool> {
    let state = load_state(home);
    let Some(recorded) = state.files.get(name) else {
        return Ok(false);
    };
    if recorded.source != "update" || !path.exists() {
        return Ok(false);
    }
    Ok(file_hash(path).ok().as_deref() == Some(recorded.sha256.as_str()) && looks_valid(path))
}

pub fn record_file(home: &Path, name: &str, source: &str) -> Result<()> {
    let path = home.join(name);
    if !path.exists() {
        return Ok(());
    }
    let mut state = load_state(home);
    let hash = file_hash(&path)?;
    let now = now_ts();
    state.files.insert(
        name.to_owned(),
        GeoFileState {
            sha256: hash,
            source: source.to_owned(),
            updated_at: now,
        },
    );
    if source == "update" {
        state.updated_at = Some(now);
        state.last_error = None;
    }
    save_state(home, &state)
}

pub fn snapshot(home: &Path) -> Result<GeoSnapshot> {
    let mut files = BTreeMap::new();
    for name in FILES {
        let path = home.join(name);
        if path.exists() {
            files.insert((*name).to_owned(), file_bytes(&path)?);
        }
    }
    let backup = backup_dir(home);
    private_dir(&backup)?;
    for (name, bytes) in &files {
        atomic(&backup.join(name), bytes)?;
    }
    Ok(GeoSnapshot {
        files,
        state: load_state(home),
    })
}

pub fn restore(home: &Path, snapshot: &GeoSnapshot) -> Result<()> {
    for name in FILES {
        let path = home.join(name);
        if let Some(bytes) = snapshot.files.get(*name) {
            atomic(&path, bytes)?;
        } else if path.exists() {
            fs::remove_file(&path).map_err(|_| "storage")?;
        }
    }
    save_state(home, &snapshot.state)
}

pub fn required_files(yaml: &[u8]) -> Vec<String> {
    let content = String::from_utf8_lossy(yaml).to_ascii_lowercase();
    let geodata_mode = content.contains("geodata-mode: true");
    let mut files = Vec::new();
    if content.contains("geosite") {
        files.push("geosite.dat".into());
    }
    if content.contains("ip-asn") || content.contains("ipasn") {
        files.push("ASN.mmdb".into());
    }
    if content.contains("geoip") {
        files.push(if geodata_mode {
            "geoip.dat".into()
        } else {
            "Country.mmdb".into()
        });
    }
    files
}

pub fn inspect_after_update(home: &Path, required: &[String]) -> Result<Vec<String>> {
    let mut changed = Vec::new();
    let before = load_state(home);
    for name in required {
        let path = home.join(name);
        if !looks_valid(&path) {
            return Err("geo_invalid".into());
        }
    }
    for name in FILES {
        let path = home.join(name);
        if !path.exists() {
            continue;
        }
        if !looks_valid(&path) {
            return Err("geo_invalid".into());
        }
        let hash = file_hash(&path)?;
        if before
            .files
            .get(*name)
            .is_none_or(|recorded| recorded.sha256 != hash)
        {
            changed.push((*name).to_owned());
        }
    }
    Ok(changed)
}

pub fn commit_update(home: &Path, changed: &[String]) -> Result<()> {
    let mut state = load_state(home);
    let now = now_ts();
    for name in FILES {
        let path = home.join(name);
        if !path.exists() {
            continue;
        }
        let source = if changed.iter().any(|item| item == name) {
            "update"
        } else {
            state
                .files
                .get(*name)
                .map(|file| file.source.as_str())
                .unwrap_or("bundle")
        };
        state.files.insert(
            (*name).to_owned(),
            GeoFileState {
                sha256: file_hash(&path)?,
                source: source.to_owned(),
                updated_at: now,
            },
        );
    }
    state.updated_at = Some(now);
    state.last_error = None;
    save_state(home, &state)
}

pub fn set_error(home: &Path, error: &str) -> Result<()> {
    let mut state = load_state(home);
    state.last_error = Some(error.to_owned());
    save_state(home, &state)
}

pub fn status(home: &Path, can_update: bool, changed: Vec<String>) -> GeoStatus {
    let state = load_state(home);
    let mut sources = Vec::new();
    let files = FILES
        .iter()
        .map(|name| {
            let path = home.join(name);
            let recorded = state.files.get(*name);
            if let Some(file) = recorded {
                sources.push(file.source.clone());
            }
            GeoFileStatus {
                name: (*name).to_owned(),
                present: path.is_file(),
                bytes: path.metadata().map(|meta| meta.len()).unwrap_or(0),
                sha256: recorded.map(|file| file.sha256.clone()),
                source: recorded.map(|file| file.source.clone()),
                updated_at: recorded.map(|file| file.updated_at),
            }
        })
        .collect();
    let source = if sources.iter().any(|item| item == "update")
        && sources.iter().any(|item| item == "bundle")
    {
        "mixed"
    } else if sources.iter().any(|item| item == "update") {
        "update"
    } else {
        "bundle"
    };
    GeoStatus {
        files,
        updated_at: state.updated_at,
        source: source.into(),
        last_error: state.last_error,
        can_update,
        changed,
    }
}
