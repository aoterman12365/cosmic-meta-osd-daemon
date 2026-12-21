use serde::Serialize;
use std::fs;
use std::path::Path;

#[derive(Clone, Debug, Default, Serialize)]
pub struct BatteryInfo {
    pub available: bool,
    pub percent: f32,
    pub status: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct TemperatureInfo {
    pub available: bool,
    pub celsius: f32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct CpuInfo {
    pub available: bool,
    pub percent: f32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct MemoryInfo {
    pub available: bool,
    pub percent: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct SystemSnapshot {
    pub version: u32,
    pub updated_ms: i64,
    pub battery: BatteryInfo,
    pub temperature: TemperatureInfo,
    pub cpu: CpuInfo,
    pub memory: MemoryInfo,
}

pub struct SystemSampler {
    last_cpu: Option<(u64, u64)>,
}

impl SystemSampler {
    pub fn new() -> Self {
        Self {
            last_cpu: read_cpu_times().map(|(busy, total)| (busy, total)),
        }
    }

    pub fn sample(&mut self, now_ms: i64) -> SystemSnapshot {
        let cpu = self.sample_cpu();
        SystemSnapshot {
            version: 1,
            updated_ms: now_ms,
            battery: read_battery(),
            temperature: read_temperature(),
            cpu,
            memory: read_memory(),
        }
    }

    fn sample_cpu(&mut self) -> CpuInfo {
        let Some((busy, total)) = read_cpu_times() else {
            return CpuInfo::default();
        };
        let percent = if let Some((last_busy, last_total)) = self.last_cpu {
            let dt = total.saturating_sub(last_total);
            let db = busy.saturating_sub(last_busy);
            if dt > 0 {
                (db as f32 / dt as f32 * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            }
        } else {
            0.0
        };
        self.last_cpu = Some((busy, total));
        CpuInfo {
            available: true,
            percent,
        }
    }
}

fn read_cpu_times() -> Option<(u64, u64)> {
    let text = fs::read_to_string("/proc/stat").ok()?;
    let line = text.lines().next()?;
    let mut parts = line.split_whitespace();
    if parts.next()? != "cpu" {
        return None;
    }
    let mut vals = [0u64; 8];
    for v in vals.iter_mut() {
        if let Some(s) = parts.next() {
            *v = s.parse::<u64>().unwrap_or(0);
        }
    }
    // user, nice, system, idle, iowait, irq, softirq, steal
    let idle = vals[3].saturating_add(vals[4]);
    let total: u64 = vals.iter().copied().sum();
    let busy = total.saturating_sub(idle);
    Some((busy, total))
}

fn read_memory() -> MemoryInfo {
    let Ok(text) = fs::read_to_string("/proc/meminfo") else {
        return MemoryInfo::default();
    };
    let mut total = 0u64;
    let mut available = 0u64;
    let mut free = 0u64;
    let mut buffers = 0u64;
    let mut cached = 0u64;
    for line in text.lines() {
        let mut it = line.split_whitespace();
        let key = it.next().unwrap_or("");
        let val = it.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        match key {
            "MemTotal:" => total = val,
            "MemAvailable:" => available = val,
            "MemFree:" => free = val,
            "Buffers:" => buffers = val,
            "Cached:" => cached = val,
            _ => {}
        }
    }
    if total == 0 {
        return MemoryInfo::default();
    }
    if available == 0 {
        available = free.saturating_add(buffers).saturating_add(cached);
    }
    let used = total.saturating_sub(available);
    MemoryInfo {
        available: true,
        percent: (used as f32 / total as f32 * 100.0).clamp(0.0, 100.0),
    }
}

fn read_battery() -> BatteryInfo {
    let Ok(rd) = fs::read_dir("/sys/class/power_supply") else {
        return BatteryInfo::default();
    };
    let mut names: Vec<String> = rd
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    let mut fallback: Option<BatteryInfo> = None;
    for name in names {
        let dir = Path::new("/sys/class/power_supply").join(&name);
        let ty = fs::read_to_string(dir.join("type"))
            .unwrap_or_default()
            .trim()
            .to_string();
        if ty != "Battery" {
            continue;
        }
        let percent = read_battery_percent(&dir);
        let Some(percent) = percent else {
            continue;
        };
        let status = fs::read_to_string(dir.join("status"))
            .unwrap_or_default()
            .trim()
            .to_string();
        let info = BatteryInfo {
            available: true,
            percent,
            status,
        };
        if name.starts_with("BAT") {
            return info;
        }
        if fallback.is_none() {
            fallback = Some(info);
        }
    }
    fallback.unwrap_or_default()
}

fn read_battery_percent(dir: &Path) -> Option<f32> {
    if let Ok(s) = fs::read_to_string(dir.join("capacity")) {
        if let Ok(v) = s.trim().parse::<f32>() {
            return Some(v.clamp(0.0, 100.0));
        }
    }
    let read_num = |file: &str| -> Option<f64> {
        fs::read_to_string(dir.join(file))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
    };
    if let (Some(now), Some(full)) = (read_num("energy_now"), read_num("energy_full")) {
        if full > 0.0 {
            return Some((now / full * 100.0).clamp(0.0, 100.0) as f32);
        }
    }
    if let (Some(now), Some(full)) = (read_num("charge_now"), read_num("charge_full")) {
        if full > 0.0 {
            return Some((now / full * 100.0).clamp(0.0, 100.0) as f32);
        }
    }
    None
}

fn temp_sane(c: f32) -> bool {
    c.is_finite() && c > -40.0 && c < 200.0
}

fn read_temperature() -> TemperatureInfo {
    // Prefer CPU package thermal zones.
    let priorities = [
        ("x86_pkg_temp", 100),
        ("TCPU", 85),
        ("TCPU_PCI", 80),
        ("cpu-thermal", 75),
        ("cpu_thermal", 75),
        ("soc_thermal", 65),
        ("acpitz", 10),
    ];
    let mut best: Option<(i32, f32)> = None;
    if let Ok(rd) = fs::read_dir("/sys/class/thermal") {
        for ent in rd.flatten() {
            let path = ent.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.starts_with("thermal_zone") {
                continue;
            }
            let ty = fs::read_to_string(path.join("type"))
                .unwrap_or_default()
                .trim()
                .to_string();
            let Some(prio) = priorities.iter().find(|(p, _)| *p == ty).map(|(_, v)| *v) else {
                continue;
            };
            let Ok(raw) = fs::read_to_string(path.join("temp")) else {
                continue;
            };
            let Ok(milli) = raw.trim().parse::<f32>() else {
                continue;
            };
            let c = milli / 1000.0;
            if !temp_sane(c) {
                continue;
            }
            if best.map(|(p, _)| prio > p).unwrap_or(true) {
                best = Some((prio, c));
            }
        }
    }
    if let Some((_, c)) = best {
        return TemperatureInfo {
            available: true,
            celsius: c,
        };
    }
    // Fallback to hwmon CPU sensors.
    let hw_priorities = [("coretemp", 100), ("k10temp", 95), ("zenpower", 95)];
    let mut best_hw: Option<(i32, f32)> = None;
    if let Ok(rd) = fs::read_dir("/sys/class/hwmon") {
        for ent in rd.flatten() {
            let dir = ent.path();
            let name = fs::read_to_string(dir.join("name"))
                .unwrap_or_default()
                .trim()
                .to_string();
            let Some(prio) = hw_priorities
                .iter()
                .find(|(p, _)| *p == name)
                .map(|(_, v)| *v)
            else {
                continue;
            };
            // Prefer label "Package id 0" or temp1_input.
            let mut picked: Option<f32> = None;
            for i in 1..=16 {
                let label_path = dir.join(format!("temp{i}_label"));
                let input_path = dir.join(format!("temp{i}_input"));
                let Ok(raw) = fs::read_to_string(&input_path) else {
                    continue;
                };
                let Ok(milli) = raw.trim().parse::<f32>() else {
                    continue;
                };
                let c = milli / 1000.0;
                if !temp_sane(c) {
                    continue;
                }
                let label = fs::read_to_string(&label_path).unwrap_or_default();
                let label = label.trim();
                if label.contains("Package") || label.contains("Tctl") || i == 1 {
                    picked = Some(c);
                    if label.contains("Package") || label.contains("Tctl") {
                        break;
                    }
                }
            }
            if let Some(c) = picked {
                if best_hw.map(|(p, _)| prio > p).unwrap_or(true) {
                    best_hw = Some((prio, c));
                }
            }
        }
    }
    if let Some((_, c)) = best_hw {
        return TemperatureInfo {
            available: true,
            celsius: c,
        };
    }
    TemperatureInfo::default()
}
