use super::platform;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashMap, time::Instant};

pub type Sample = Result<Value, &'static str>;
pub type Ticks = [u64; 4];
#[derive(Default)]
pub struct Cpu {
    last: Vec<Ticks>,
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
#[derive(Clone, Copy, Default)]
pub struct Proc {
    pub pid: u64,
    pub start: u64,
    pub cpu: u64,
    pub bytes: u64,
    pub read: u64,
    pub written: u64,
}
#[derive(Default)]
pub struct ProcessInfo {
    pub name: String,
    pub display_name: Option<String>,
    pub user: Option<String>,
    pub threads: Option<u32>,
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
        rows: Vec<Proc>,
        now: Instant,
        private: bool,
        mut resolve: impl FnMut(u64, u64) -> Option<ProcessInfo>,
    ) -> Sample {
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
            let mut row = json!({
                "cpu":cpu, "memory":p.bytes, "cpuMs":p.cpu / 1_000_000,
                "read":p.read, "written":p.written
            });
            if private {
                let label = self.aliases.entry(id).or_insert_with(|| {
                    self.next += 1;
                    self.next
                });
                row["name"] = json!(format!("#{label:02}"));
            } else {
                let Some(info) = resolve(p.pid, p.start) else {
                    continue;
                };
                if let Some(display) = info
                    .display_name
                    .filter(|s| !s.is_empty() && s != &info.name)
                {
                    row["name"] = Value::String(display);
                    row["executable"] = Value::String(info.name);
                } else {
                    row["name"] = Value::String(info.name);
                }
                row["pid"] = json!(p.pid);
                row["threads"] = json!(info.threads);
                row["user"] = json!(info.user);
            }
            processes.push(row);
        }
        self.aliases
            .retain(|k, _| private && self.last.contains_key(k));
        let mut value = json!({"private":private,
            "basis":if cfg!(target_os="macos"){"footprint"}else{"rss"}});
        value["rows"] = Value::Array(processes);
        Ok(value)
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
