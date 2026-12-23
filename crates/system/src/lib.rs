use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BatteryInfo {
    pub available: bool,
    pub percent: f32,
    pub status: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TemperatureInfo {
    pub available: bool,
    pub celsius: f32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CpuInfo {
    pub available: bool,
    pub percent: f32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MemoryInfo {
    pub available: bool,
    pub percent: f32,
    pub used_gb: f32,
    pub total_gb: f32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NetworkInfo {
    pub available: bool,
    pub connected: bool,
    pub kind: String,
    pub interface: String,
    pub rx_bps: f64,
    pub tx_bps: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct VolumeInfo {
    pub available: bool,
    pub percent: f32,
    pub muted: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SystemSnapshot {
    pub version: u32,
    pub updated_ms: i64,
    pub battery: BatteryInfo,
    pub temperature: TemperatureInfo,
    pub cpu: CpuInfo,
    pub memory: MemoryInfo,
    pub network: NetworkInfo,
    pub volume: VolumeInfo,
}

pub struct SystemSampler {
    last_cpu: Option<(u64, u64)>,
    last_net: Option<(String, u64, u64, i64)>,
}

impl SystemSampler {
    pub fn new() -> Self {
        Self {
            last_cpu: read_cpu_times().map(|(busy, total)| (busy, total)),
            last_net: None,
        }
    }

    pub fn sample(&mut self, now_ms: i64, interests: Option<&HashSet<String>>) -> SystemSnapshot {
        let wants = |name: &str| interests.map(|s| s.contains(name)).unwrap_or(true);
        let cpu = if wants("cpu") {
            self.sample_cpu()
        } else {
            CpuInfo::default()
        };
        SystemSnapshot {
            version: 2,
            updated_ms: now_ms,
            battery: if wants("battery") { read_battery() } else { BatteryInfo::default() },
            temperature: if wants("temperature") { read_temperature() } else { TemperatureInfo::default() },
            cpu,
            memory: if wants("memory") { read_memory() } else { MemoryInfo::default() },
            network: if wants("network") {
                self.sample_network(now_ms)
            } else {
                NetworkInfo::default()
            },
            volume: if wants("volume") { read_volume() } else { VolumeInfo::default() },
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

    fn sample_network(&mut self, now_ms: i64) -> NetworkInfo {
        let Some(iface) = default_route_interface() else {
            self.last_net = None;
            return NetworkInfo {
                available: true,
                connected: false,
                kind: "offline".into(),
                ..NetworkInfo::default()
            };
        };
        let base = Path::new("/sys/class/net").join(&iface);
        let state = fs::read_to_string(base.join("operstate"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let connected = state != "down" && state != "notpresent" && state != "lowerlayerdown";
        let has_wireless = base.join("wireless").exists() || iface.starts_with("wl");
        let kind = if has_wireless {
            "wifi"
        } else if iface.starts_with("en") || iface.starts_with("eth") {
            "ethernet"
        } else {
            "other"
        };
        let bytes = read_net_bytes(&iface);
        let mut rx_bps = 0.0f64;
        let mut tx_bps = 0.0f64;
        if let Some((rx, tx)) = bytes {
            if let Some((last_iface, last_rx, last_tx, last_ms)) = &self.last_net {
                if last_iface == &iface && now_ms > *last_ms {
                    let dt = (now_ms - *last_ms) as f64 / 1000.0;
                    if dt > 0.0 {
                        rx_bps = rx.saturating_sub(*last_rx) as f64 / dt;
                        tx_bps = tx.saturating_sub(*last_tx) as f64 / dt;
                    }
                }
            }
            self.last_net = Some((iface.clone(), rx, tx, now_ms));
        }
        NetworkInfo {
            available: true,
            connected,
            kind: kind.to_string(),
            interface: iface,
            rx_bps,
            tx_bps,
        }
    }
}

fn default_route_interface() -> Option<String> {
    let text = fs::read_to_string("/proc/net/route").ok()?;
    let mut best: Option<(u32, String)> = None;
    for line in text.lines().skip(1) {
        let mut it = line.split_whitespace();
        let iface = it.next()?.to_string();
        let dest = it.next()?;
        let _gateway = it.next()?;
        let flags = u32::from_str_radix(it.next()?, 16).ok()?;
        let _refcnt = it.next()?;
        let _use = it.next()?;
        let metric = it.next()?.parse::<u32>().unwrap_or(u32::MAX);
        let mask = it.next().unwrap_or("0");
        if dest == "00000000" && mask == "00000000" && (flags & 0x1) != 0 {
            if best.as_ref().map(|(m, _)| metric < *m).unwrap_or(true) {
                best = Some((metric, iface));
            }
        }
    }
    best.map(|(_, i)| i)
}

fn read_net_bytes(iface: &str) -> Option<(u64, u64)> {
    let text = fs::read_to_string("/proc/net/dev").ok()?;
    for line in text.lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        if name.trim() != iface {
            continue;
        }
        let cols: Vec<&str> = rest.split_whitespace().collect();
        if cols.len() < 9 {
            return None;
        }
        let rx = cols[0].parse::<u64>().ok()?;
        let tx = cols[8].parse::<u64>().ok()?;
        return Some((rx, tx));
    }
    None
}

fn read_volume() -> VolumeInfo {
    if let Ok(out) = Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(v) = parse_wpctl_volume(&text) {
                return v;
            }
        }
    }
    if let Ok(out) = Command::new("pactl")
        .args(["get-sink-volume", "@DEFAULT_SINK@"])
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(percent) = parse_pactl_percent(&text) {
                let muted = Command::new("pactl")
                    .args(["get-sink-mute", "@DEFAULT_SINK@"])
                    .output()
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).contains("yes"))
                    .unwrap_or(false);
                return VolumeInfo {
                    available: true,
                    percent,
                    muted,
                };
            }
        }
    }
    VolumeInfo::default()
}

pub fn parse_wpctl_volume(text: &str) -> Option<VolumeInfo> {
    // "Volume: 0.40" or "Volume: 0.40 [MUTED]"
    let rest = text.split("Volume:").nth(1)?;
    let num = rest.split_whitespace().next()?;
    let volume = num.parse::<f32>().ok()?;
    Some(VolumeInfo {
        available: true,
        percent: (volume * 100.0).clamp(0.0, 150.0),
        muted: text.contains("[MUTED]") || text.contains("MUTED"),
    })
}

fn parse_pactl_percent(text: &str) -> Option<f32> {
    for part in text.split_whitespace() {
        if let Some(v) = part.strip_suffix('%') {
            if let Ok(p) = v.parse::<f32>() {
                return Some(p.clamp(0.0, 150.0));
            }
        }
    }
    None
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
        used_gb: used as f32 / (1024.0 * 1024.0),
        total_gb: total as f32 / (1024.0 * 1024.0),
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
