use super::platform;
use crate::state::contains_ascii;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{cmp::Ordering, collections::HashMap, time::Instant};

pub type Sample = Result<Value, &'static str>;
pub type Ticks = [u64; 4];
#[derive(Default)]
pub struct Cpu {
    last: Vec<Ticks>,
    #[cfg(target_os = "macos")]
    pub scratch: Vec<Ticks>,
    topology: Value,
}
impl Cpu {
    pub fn read(
        &mut self,
        now: Vec<Ticks>,
        detail: bool,
        topology: impl FnOnce() -> Value,
    ) -> Sample {
        let prev = std::mem::replace(&mut self.last, now);
        #[cfg(target_os = "macos")]
        let prev = {
            self.scratch = prev;
            &self.scratch
        };
        if self.last.is_empty() {
            return Err("error");
        }
        if self.last.len() != prev.len() {
            self.topology = topology();
            return Err("warming");
        }
        let mut cores = Vec::new();
        let mut sums = [0u128; 4];
        for (id, (raw, old)) in self.last.iter().zip(prev).enumerate() {
            let mut diff = [0u128; 4];
            for k in 0..4 {
                diff[k] = raw[k].checked_sub(old[k]).ok_or("warming")? as u128;
                sums[k] += diff[k];
            }
            let total = diff.iter().sum::<u128>();
            if detail {
                cores.push(
                    json!({"id":id,"kind":self.topology["types"][id.to_string()],
                    "pct":(total>0).then(||100.*(total-diff[2]) as f64 / total as f64)}),
                );
            }
        }
        let total = sums.iter().sum::<u128>();
        if total == 0 {
            return Err("warming");
        }
        let pct = |n: u128| 100. * n as f64 / total as f64;
        Ok(
            json!({"busyPct":pct(total-sums[2]),"userPct":pct(sums[0]+sums[3]),"systemPct":pct(sums[1]),
            "idlePct":pct(sums[2]),"cores":cores,"groups":self.topology["groups"]}),
        )
    }
}

#[cfg(any(target_os = "macos", test))]
pub fn vm([total, page, anon, purge, wire, comp, external]: [u64; 7]) -> Sample {
    let bytes = |n: u64| n.checked_mul(page).ok_or("error");
    let app = bytes(anon.saturating_sub(purge))?;
    let wired = bytes(wire)?;
    let compressed = bytes(comp)?;
    let used = app
        .checked_add(wired)
        .and_then(|n| n.checked_add(compressed))
        .ok_or("error")?;
    if used > total || total == 0 || page == 0 {
        return Err("error");
    }
    Ok(
        json!({"usedBytes":used,"totalBytes":total,"appEstimateBytes":app,"wiredBytes":wired,"compressedBytes":compressed,
        "cacheEstimateBytes":bytes(external.saturating_add(purge))?}),
    )
}

#[derive(Deserialize)]
pub struct Counter {
    pub key: String,
    pub index: u64,
    pub rx: u64,
    pub tx: u64,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub kind: String,
}
impl Counter {
    pub fn connected(&self) -> bool {
        !matches!(self.status.as_str(), "disabled" | "down")
    }
}
type Device = (String, u64, String, String);
type Baseline = (u64, u64, Instant, u64);
#[derive(Default)]
pub struct Rates {
    baselines: HashMap<Device, Baseline>,
    next: u64,
}
impl Rates {
    pub fn read(&mut self, rows: Vec<Counter>, now: Instant) -> Sample {
        let old = std::mem::take(&mut self.baselines);
        if rows.is_empty() {
            return Err("unsupported");
        }
        let mut out = Vec::new();
        for r in rows.into_iter().filter(Counter::connected) {
            let key = (r.key.clone(), r.index, r.kind.clone(), r.status.clone());
            if self.baselines.contains_key(&key) {
                continue;
            }
            let delta = old.get(&key).and_then(|&(rx, tx, t, id)| {
                let dt = now.duration_since(t).as_secs_f64();
                if dt <= 0. {
                    return None;
                }
                Some((
                    r.rx.checked_sub(rx)? as f64 / dt,
                    r.tx.checked_sub(tx)? as f64 / dt,
                    id,
                ))
            });
            let id = delta.map(|d| d.2).unwrap_or_else(|| {
                self.next += 1;
                self.next
            });
            self.baselines.insert(key, (r.rx, r.tx, now, id));
            out.push(json!({"key":r.key,"id":id,"kind":r.kind,"status":r.status,
                "physical":matches!(r.kind.as_str(),"wifi"|"ethernet"),
                "rx":r.rx.to_string(),"tx":r.tx.to_string(),"down":delta.map(|d|d.0),"up":delta.map(|d|d.1)}));
        }
        Ok(Value::Array(out))
    }
}
pub fn network(rows: &Value, key: Option<&str>) -> Option<(u64, u64)> {
    rows.as_array()?
        .iter()
        .filter(|r| match key {
            None => r["physical"] == true,
            Some(k) => r["key"] == k,
        })
        .filter_map(|r| Some((r["down"].as_f64()?, r["up"].as_f64()?)))
        .reduce(|(a, b), (x, y)| (a + x, b + y))
        .map(|(x, y)| (x.round() as u64, y.round() as u64))
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Proc {
    pub pid: u64,
    pub start: u64,
    pub cpu: u64,
    pub bytes: u64,
    pub read: u64,
    pub written: u64,
    #[cfg(target_os = "macos")]
    pub uid: u32,
    #[cfg(target_os = "macos")]
    pub threads: u32,
    #[cfg(target_os = "macos")]
    pub has_uid: u8,
    #[cfg(target_os = "macos")]
    pub has_info: u8,
    #[cfg(target_os = "macos")]
    pub name: [u8; 62],
}

impl Default for Proc {
    fn default() -> Self {
        Self {
            pid: 0,
            start: 0,
            cpu: 0,
            bytes: 0,
            read: 0,
            written: 0,
            #[cfg(target_os = "macos")]
            uid: 0,
            #[cfg(target_os = "macos")]
            threads: 0,
            #[cfg(target_os = "macos")]
            has_uid: 0,
            #[cfg(target_os = "macos")]
            has_info: 0,
            #[cfg(target_os = "macos")]
            name: [0; 62],
        }
    }
}

pub const DEFAULT_PROCESS_LIMIT: usize = 100;
pub const MAX_PROCESS_LIMIT: usize = 250;

fn default_process_sort() -> String {
    "cpu".to_string()
}

fn default_true() -> bool {
    true
}

fn default_process_limit() -> usize {
    DEFAULT_PROCESS_LIMIT
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessQuery {
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub query: String,
    #[serde(default = "default_process_sort")]
    pub sort_by: String,
    #[serde(default = "default_true")]
    pub desc: bool,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "default_process_limit")]
    pub limit: usize,
}

impl Default for ProcessQuery {
    fn default() -> Self {
        Self {
            revision: 0,
            query: String::new(),
            sort_by: default_process_sort(),
            desc: true,
            offset: 0,
            limit: DEFAULT_PROCESS_LIMIT,
        }
    }
}

#[derive(Default)]
pub struct ProcessInfo {
    pub name: String,
    pub display_name: Option<String>,
    pub user: Option<String>,
    pub threads: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct ProcessEntry {
    pub name: String,
    pub executable: Option<String>,
    pub pid: Option<u64>,
    pub user: Option<String>,
    pub threads: Option<u32>,
    pub cpu: Option<f64>,
    pub cpu_ms: u64,
    pub memory: u64,
    pub read: u64,
    pub written: u64,
}

#[derive(Clone, Debug)]
pub struct ProcessSnapshot {
    pub private: bool,
    pub basis: &'static str,
    pub rows: Vec<ProcessEntry>,
}

fn format_u64_buf(mut n: u64, buf: &mut [u8; 20]) -> &str {
    let mut pos = buf.len();
    if n == 0 {
        pos -= 1;
        buf[pos] = b'0';
    } else {
        while n > 0 {
            pos -= 1;
            buf[pos] = b'0' + (n % 10) as u8;
            n /= 10;
        }
    }
    std::str::from_utf8(&buf[pos..]).unwrap_or_default()
}

pub(crate) fn cmp_natural_ci(a: &str, b: &str) -> Ordering {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < ab.len() && j < bb.len() {
        if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let (ai0, bj0) = (i, j);
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let a_sig = &ab[ai0..i];
            let b_sig = &bb[bj0..j];
            let a_trim = &a_sig[a_sig.iter().position(|&c| c != b'0').unwrap_or(a_sig.len())..];
            let b_trim = &b_sig[b_sig.iter().position(|&c| c != b'0').unwrap_or(b_sig.len())..];
            let ord = a_trim
                .len()
                .cmp(&b_trim.len())
                .then_with(|| a_trim.cmp(b_trim))
                .then_with(|| a_sig.len().cmp(&b_sig.len()));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let ord = ab[i].to_ascii_lowercase().cmp(&bb[j].to_ascii_lowercase());
            if ord != Ordering::Equal {
                return ord;
            }
            i += 1;
            j += 1;
        }
    }
    (ab.len() - i).cmp(&(bb.len() - j))
}

fn cmp_opt<T>(
    a: Option<T>,
    b: Option<T>,
    desc: bool,
    cmp_some: impl FnOnce(T, T) -> Ordering,
) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => {
            let ord = cmp_some(x, y);
            if desc {
                ord.reverse()
            } else {
                ord
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn entry_matches_query(entry: &ProcessEntry, term: &str) -> bool {
    if term.is_empty() {
        return true;
    }
    if contains_ascii(&entry.name, term)
        || entry
            .executable
            .as_deref()
            .is_some_and(|s| contains_ascii(s, term))
        || entry
            .user
            .as_deref()
            .is_some_and(|s| contains_ascii(s, term))
    {
        return true;
    }
    if let Some(pid) = entry.pid {
        let mut buf = [0u8; 20];
        if contains_ascii(format_u64_buf(pid, &mut buf), term) {
            return true;
        }
    }
    false
}

impl ProcessSnapshot {
    pub fn to_value(&self, query: &ProcessQuery) -> Value {
        let term = query.query.trim();
        let total_count = self.rows.len();
        let mut matched: Vec<&ProcessEntry> = if term.is_empty() {
            self.rows.iter().collect()
        } else {
            self.rows
                .iter()
                .filter(|entry| entry_matches_query(entry, term))
                .collect()
        };
        let matched_count = matched.len();
        let desc = query.desc;
        let sort_key = query.sort_by.as_str();
        let order = |a: &&ProcessEntry, b: &&ProcessEntry| {
            let primary = match sort_key {
                "name" => {
                    let o = cmp_natural_ci(&a.name, &b.name);
                    if desc {
                        o.reverse()
                    } else {
                        o
                    }
                }
                "user" => cmp_opt(a.user.as_deref(), b.user.as_deref(), desc, cmp_natural_ci),
                "pid" => cmp_opt(a.pid, b.pid, desc, |x, y| x.cmp(&y)),
                "threads" => cmp_opt(a.threads, b.threads, desc, |x, y| x.cmp(&y)),
                "memory" => {
                    let o = a.memory.cmp(&b.memory);
                    if desc {
                        o.reverse()
                    } else {
                        o
                    }
                }
                "cpuMs" => {
                    let o = a.cpu_ms.cmp(&b.cpu_ms);
                    if desc {
                        o.reverse()
                    } else {
                        o
                    }
                }
                "read" => {
                    let o = a.read.cmp(&b.read);
                    if desc {
                        o.reverse()
                    } else {
                        o
                    }
                }
                "written" => {
                    let o = a.written.cmp(&b.written);
                    if desc {
                        o.reverse()
                    } else {
                        o
                    }
                }
                _ => cmp_opt(a.cpu, b.cpu, desc, |x, y| x.total_cmp(&y)),
            };
            primary
                .then_with(|| a.pid.unwrap_or(0).cmp(&b.pid.unwrap_or(0)))
                .then_with(|| cmp_natural_ci(&a.name, &b.name))
        };

        let limit = query.limit.clamp(1, MAX_PROCESS_LIMIT);
        let offset = query.offset.min(matched_count);
        let end = offset.saturating_add(limit).min(matched_count);
        if end < matched.len() {
            matched.select_nth_unstable_by(end, order);
            matched.truncate(end);
        }
        if offset > 0 && offset < matched.len() {
            matched.select_nth_unstable_by(offset, order);
        }
        let slice = &mut matched[offset..end];
        slice.sort_unstable_by(order);

        let rows: Vec<Value> = slice
            .iter()
            .map(|entry| {
                let mut row = json!({
                    "name": entry.name,
                    "cpu": entry.cpu,
                    "memory": entry.memory,
                    "cpuMs": entry.cpu_ms,
                    "read": entry.read,
                    "written": entry.written,
                });
                if !self.private {
                    if let Some(exec) = &entry.executable {
                        row["executable"] = Value::String(exec.clone());
                    }
                    row["pid"] = json!(entry.pid);
                    row["threads"] = json!(entry.threads);
                    row["user"] = json!(entry.user);
                }
                row
            })
            .collect();

        json!({
            "private": self.private,
            "basis": self.basis,
            "totalCount": total_count,
            "matchedCount": matched_count,
            "offset": offset,
            "queryRevision": query.revision,
            "rows": rows,
        })
    }
}

type Identity = (u64, u64);
#[derive(Default)]
pub struct Processes {
    last: HashMap<Identity, u64>,
    time: Option<Instant>,
    aliases: HashMap<Identity, u64>,
    next: u64,
}
impl Processes {
    pub fn read(
        &mut self,
        rows: &[Proc],
        now: Instant,
        private: bool,
        mut resolve: impl FnMut(&Proc) -> Option<ProcessInfo>,
    ) -> Result<ProcessSnapshot, &'static str> {
        if rows.is_empty() {
            return Err("denied");
        }
        let last = std::mem::take(&mut self.last);
        let elapsed = self
            .time
            .replace(now)
            .map(|t| now.duration_since(t).as_nanos())
            .filter(|&dt| dt > 0);
        let mut processes = Vec::with_capacity(rows.len());
        for p in rows {
            let id = (p.pid, p.start);
            let cpu = last
                .get(&id)
                .and_then(|v| Some(100. * p.cpu.checked_sub(*v)? as f64 / elapsed? as f64));
            self.last.insert(id, p.cpu);
            let entry = if private {
                let label = self.aliases.entry(id).or_insert_with(|| {
                    self.next += 1;
                    self.next
                });
                ProcessEntry {
                    name: format!("#{label:02}"),
                    executable: None,
                    pid: None,
                    user: None,
                    threads: None,
                    cpu,
                    cpu_ms: p.cpu / 1_000_000,
                    memory: p.bytes,
                    read: p.read,
                    written: p.written,
                }
            } else {
                let Some(info) = resolve(p) else {
                    continue;
                };
                let (name, executable) = match info
                    .display_name
                    .filter(|s| !s.is_empty() && s != &info.name)
                {
                    Some(display) => (display, Some(info.name)),
                    None => (info.name, None),
                };
                ProcessEntry {
                    name,
                    executable,
                    pid: Some(p.pid),
                    user: info.user,
                    threads: info.threads,
                    cpu,
                    cpu_ms: p.cpu / 1_000_000,
                    memory: p.bytes,
                    read: p.read,
                    written: p.written,
                }
            };
            processes.push(entry);
        }
        self.aliases
            .retain(|k, _| private && self.last.contains_key(k));
        Ok(ProcessSnapshot {
            private,
            basis: if cfg!(target_os = "macos") {
                "footprint"
            } else {
                "rss"
            },
            rows: processes,
        })
    }
}

pub fn volume(mut raw: Value) -> Sample {
    let total = raw["total"].as_u64().filter(|v| *v > 0).ok_or("error")?;
    let available = raw["available"].as_u64().ok_or("error")?;
    let used = total.checked_sub(available).ok_or("error")?;
    raw["used"] = json!(used);
    raw["usedPct"] = json!(100. * used as f64 / total as f64);
    Ok(raw)
}

#[derive(Default)]
pub struct Sampler {
    pub cpu: Cpu,
    pub rates: Rates,
    pub processes: Processes,
    pub os: platform::System,
}
