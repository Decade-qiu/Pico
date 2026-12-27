use super::{samples::*, Source};
use serde_json::{json, Value};
use std::time::Instant;
#[cfg(target_os = "linux")]
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub struct System {
    sys: sysinfo::System,
    #[cfg(target_os = "windows")]
    warmed: bool,
}
pub fn events(_: bool) {}
pub fn levels() -> (Sample, Sample) {
    (Err("unsupported"), Err("unsupported"))
}

impl Sampler {
    pub fn sample_processes(&mut self, private: bool) -> Result<ProcessSnapshot, &'static str> {
        use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate};
        let sys = &mut self.os.sys;
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .without_tasks()
                .with_cpu()
                .with_memory()
                .with_disk_usage(),
        );
        let rows: Vec<Proc> = sys
            .processes()
            .iter()
            .map(|(pid, p)| Proc {
                pid: pid.as_u32() as u64,
                start: p.start_time(),
                cpu: p.accumulated_cpu_time().saturating_mul(1000000),
                bytes: p.memory(),
                read: p.disk_usage().total_read_bytes,
                written: p.disk_usage().total_written_bytes,
            })
            .collect();
        self.processes
            .read(&rows, Instant::now(), private, |proc_row| {
                let p = sys.process(Pid::from_u32(proc_row.pid as u32))?;
                (p.start_time() == proc_row.start).then(|| ProcessInfo {
                    name: p.name().to_string_lossy().into_owned(),
                    ..Default::default()
                })
            })
    }

    pub fn sample(&mut self, src: Source, mode: u32, generation: u64) -> Sample {
        let sys = &mut self.os.sys;
        match src {
            #[cfg(target_os = "linux")]
            Source::Cpu => {
                let text = fs::read_to_string("/proc/stat").map_err(|_| "denied")?;
                let mut ticks = vec![];
                for line in text.lines().take_while(|s| s.starts_with("cpu")) {
                    let mut fields = line.split_whitespace();
                    if (fields.next() == Some("cpu")) != (mode == 0) {
                        continue;
                    }
                    let v = fields
                        .take(8)
                        .map(str::parse::<u64>)
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|_| "error")?;
                    if v.len() < 8 {
                        return Err("error");
                    }
                    // nice counts as user, iowait as idle. irq, softirq and steal count as system.
                    ticks.push([v[0], v[2] + v[5] + v[6] + v[7], v[3] + v[4], v[1]]);
                }
                self.cpu.read(ticks, mode != 0, Value::default)
            }
            #[cfg(target_os = "windows")]
            Source::Cpu => {
                use windows_sys::Win32::{
                    Foundation::FILETIME,
                    System::Threading::{GetActiveProcessorGroupCount, GetSystemTimes},
                };
                let mut idle = FILETIME::default();
                let mut kernel = FILETIME::default();
                let mut user = FILETIME::default();
                // GetSystemTimes only covers the calling group on machines with multiple groups.
                let split = unsafe {
                    GetActiveProcessorGroupCount() == 1
                        && GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0
                };
                if mode != 0 || !split {
                    sys.refresh_cpu_usage();
                }
                let warmed = std::mem::replace(&mut self.os.warmed, true);
                let mut cpu = if split {
                    let ticks =
                        |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
                    let idle = ticks(idle);
                    let system = ticks(kernel).checked_sub(idle).ok_or("error")?;
                    self.cpu
                        .read(vec![[ticks(user), system, idle, 0]], false, Value::default)?
                } else {
                    self.cpu = Cpu::default();
                    if !warmed {
                        return Err("warming");
                    }
                    json!({"busyPct":sys.global_cpu_usage(),"cores":[]})
                };
                if mode != 0 {
                    let cores = sys
                        .cpus()
                        .iter()
                        .enumerate()
                        .map(|(id, c)| json!({"id":id,"pct":c.cpu_usage()}))
                        .collect();
                    cpu["cores"] = Value::Array(cores);
                }
                Ok(cpu)
            }
            Source::Memory | Source::Swap => {
                let kind = sysinfo::MemoryRefreshKind::nothing();
                if src == Source::Swap {
                    sys.refresh_memory_specifics(kind.with_swap());
                    return Ok(json!(sys.used_swap()));
                }
                sys.refresh_memory_specifics(kind.with_ram());
                if sys.total_memory() == 0 {
                    return Err("error");
                }
                Ok(json!({"totalBytes":sys.total_memory(),"usedBytes":sys.used_memory()}))
            }
            Source::Processes => self
                .sample_processes(mode != 0)
                .map(|snap| snap.to_value(&ProcessQuery::default())),
            Source::Interfaces => self.rates.read(interfaces()?, Instant::now()),
            Source::Sensors | Source::Ssd | Source::BatteryTemp => sensors(mode, generation),
            Source::Volume => {
                let disks = sysinfo::Disks::new_with_refreshed_list_specifics(
                    sysinfo::DiskRefreshKind::nothing().with_storage(),
                );
                #[cfg(target_os = "windows")]
                let root = std::env::var("SystemDrive").unwrap_or_default() + r"\";
                #[cfg(target_os = "linux")]
                let root = "/";
                let d = disks
                    .iter()
                    .find(|d| d.mount_point() == std::path::Path::new(&root))
                    .ok_or("unsupported")?;
                volume(json!({"total":d.total_space(),"available":d.available_space()}))
            }
            Source::Battery => battery(),
            #[cfg(target_os = "windows")]
            Source::Io => {
                // Win32 volume counters, restricted to the system volume to avoid double counting.
                let disks = sysinfo::Disks::new_with_refreshed_list_specifics(
                    sysinfo::DiskRefreshKind::nothing().with_io_usage(),
                );
                let root = std::env::var("SystemDrive").map_err(|_| "unsupported")? + r"\";
                let d = disks
                    .iter()
                    .find(|d| d.mount_point() == std::path::Path::new(&root))
                    .ok_or("unsupported")?;
                let usage = d.usage();
                if usage.total_read_bytes == 0 && usage.total_written_bytes == 0 {
                    return Err("unsupported");
                }
                self.rates.read(
                    vec![Counter {
                        key: "system".into(),
                        index: 0,
                        kind: String::new(),
                        status: String::new(),
                        rx: usage.total_read_bytes,
                        tx: usage.total_written_bytes,
                    }],
                    Instant::now(),
                )
            }
            #[cfg(target_os = "linux")]
            Source::Io => {
                let mut devices = vec![];
                for dev in entries("/sys/block") {
                    if !dev.join("device").exists() {
                        continue;
                    }
                    let row = field(&dev, "stat");
                    let fields = row.split_whitespace().collect::<Vec<_>>();
                    if fields.len() < 7 {
                        continue;
                    }
                    if let (Ok(r), Ok(w)) = (fields[2].parse::<u64>(), fields[6].parse::<u64>()) {
                        devices.push(Counter {
                            key: field(&dev, "dev"),
                            index: num(&dev, "diskseq").unwrap_or_default(),
                            kind: String::new(),
                            status: String::new(),
                            rx: r * 512,
                            tx: w * 512,
                        });
                    }
                }
                self.rates.read(devices, Instant::now())
            }
        }
    }
}

#[cfg(target_os = "windows")]
pub fn interfaces() -> Result<Vec<Counter>, &'static str> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2};
    unsafe {
        let mut table = std::ptr::null_mut();
        if GetIfTable2(&mut table) != 0 || table.is_null() {
            return Err("error");
        }
        let rows =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let out = rows
            .iter()
            .map(|r| {
                let hardware = r.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
                let kind = match r.Type {
                    24 => "loopback",
                    71 if hardware => "wifi",
                    6 if hardware => "ethernet",
                    _ => "virtual",
                };
                let status = if r.AdminStatus != 1 {
                    "disabled"
                } else {
                    match r.OperStatus {
                        1 => "up",
                        2 | 7 => "down",
                        _ => "unknown",
                    }
                };
                Counter {
                    key: format!("if-{}", r.InterfaceLuid.Value),
                    index: r.InterfaceIndex.into(),
                    rx: r.InOctets,
                    tx: r.OutOctets,
                    kind: kind.into(),
                    status: status.into(),
                }
            })
            .collect();
        FreeMibTable(table.cast());
        Ok(out)
    }
}
#[cfg(target_os = "windows")]
fn battery() -> Sample {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut b = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut b) } == 0 {
        return Err("error");
    }
    if b.BatteryFlag & 128 != 0 || b.BatteryLifePercent > 100 {
        return Err("unsupported");
    }
    let status = if b.ACLineStatus == 0 {
        "discharging"
    } else if b.BatteryFlag & 8 != 0 {
        "charging"
    } else if b.BatteryLifePercent == 100 {
        "full"
    } else {
        "plugged"
    };
    Ok(json!({"percent":b.BatteryLifePercent,"status":status}))
}
#[cfg(target_os = "windows")]
pub fn sensors(_: u32, _: u64) -> Sample {
    Err("unsupported")
}

#[cfg(target_os = "linux")]
fn entries(root: &str) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
}
#[cfg(target_os = "linux")]
fn field(dir: &Path, key: &str) -> String {
    fs::read_to_string(dir.join(key))
        .unwrap_or_default()
        .trim()
        .to_owned()
}
#[cfg(target_os = "linux")]
fn num(dir: &Path, key: &str) -> Option<u64> {
    field(dir, key).parse().ok()
}
#[cfg(target_os = "linux")]
pub fn interfaces() -> Result<Vec<Counter>, &'static str> {
    let mut rows = vec![];
    let table = fs::read_to_string("/proc/net/dev").map_err(|_| "denied")?;
    for line in table.lines().skip(2) {
        let Some((name, data)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        let dir = Path::new("/sys/class/net").join(name);
        let fields = data.split_whitespace().collect::<Vec<_>>();
        if fields.len() < 9 {
            continue;
        }
        let (Ok(rx), Ok(tx)) = (fields[0].parse(), fields[8].parse()) else {
            continue;
        };
        let kind = if num(&dir, "type") == Some(772) {
            "loopback"
        } else if !dir.join("device").exists() {
            "virtual"
        } else if dir.join("wireless").exists() {
            "wifi"
        } else if num(&dir, "type") == Some(1) {
            "ethernet"
        } else {
            "unknown"
        };
        let status = match field(&dir, "operstate").as_str() {
            "up" => "up",
            "down" | "lowerlayerdown" => "down",
            _ => "unknown",
        };
        rows.push(Counter {
            key: name.into(),
            index: num(&dir, "ifindex").unwrap_or_default(),
            rx,
            tx,
            kind: kind.into(),
            status: status.into(),
        });
    }
    Ok(rows)
}
#[cfg(target_os = "linux")]
fn battery() -> Sample {
    let b = entries("/sys/class/power_supply")
        .find(|d| field(d, "type") == "Battery" && num(d, "present") != Some(0))
        .ok_or("unsupported")?;
    let pct = num(&b, "capacity").filter(|n| *n <= 100).ok_or("error")?;
    let status = match field(&b, "status").as_str() {
        "Discharging" => "discharging",
        "Charging" => "charging",
        "Full" => "full",
        "Not charging" => "plugged",
        _ => "unknown",
    };
    let mut out = json!({"percent":pct,"status":status,"cycles":num(&b,"cycle_count")});
    for unit in ["energy", "charge"] {
        if let (Some(full), Some(design)) = (
            num(&b, &format!("{unit}_full")),
            num(&b, &format!("{unit}_full_design")),
        ) {
            if design > 0 {
                out["healthPct"] = json!(100. * full as f64 / design as f64);
                break;
            }
        }
    }
    if let Some(w) = num(&b, "power_now").filter(|_| matches!(status, "charging" | "discharging")) {
        out["watts"] = json!(w as f64 / if status == "charging" { 1e6 } else { -1e6 });
    }
    Ok(out)
}
#[cfg(target_os = "linux")]
pub fn sensors(mask: u32, _: u64) -> Sample {
    if !cfg!(feature = "hardware-sensors") {
        return Err("unsupported");
    }
    let mut out = json!({});
    let mut fan = 0;
    for dir in entries("/sys/class/hwmon") {
        let driver = field(&dir, "name");
        let (bit, group) = match driver.as_str() {
            "coretemp" | "k10temp" | "zenpower" => (1, "cpuMax"),
            "amdgpu" | "nouveau" => (2, "gpuMax"),
            "nvme" => (4, "ssd"),
            _ => (0, ""),
        };
        for item in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let key = item.file_name().to_string_lossy().into_owned();
            if !key.ends_with("_input") {
                continue;
            }
            if key.starts_with("fan") && mask & 16 != 0 {
                if let Some(n) = num(&dir, &key).filter(|n| *n <= 20000) {
                    fan += 1;
                    out[format!("fan{fan}")] = json!(n)
                }
            }
            if key.starts_with("temp") && mask & bit != 0 && (bit != 4 || key == "temp1_input") {
                if let Some(n) = num(&dir, &key).filter(|n| *n > 0 && *n <= 125000) {
                    out[group] = json!(out[group]
                        .as_f64()
                        .unwrap_or_default()
                        .max(n as f64 / 1000.));
                }
            }
        }
    }
    if mask & 8 != 0 {
        for b in entries("/sys/class/power_supply").filter(|b| field(b, "type") == "Battery") {
            if let Some(n) = num(&b, "temp").filter(|n| *n <= 900) {
                out["battery"] = json!(n as f64 / 10.)
            }
        }
    }
    if out == json!({}) {
        Err("unsupported")
    } else {
        Ok(out)
    }
}
