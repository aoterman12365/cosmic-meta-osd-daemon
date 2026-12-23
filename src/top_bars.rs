use crate::system::SystemSnapshot;
use crate::{write_atomic};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;

#[derive(Clone, Debug, Serialize)]
struct BarOut {
    id: String,
    length: f32,
    width: f32,
    color: String,
    progress: f32,
}

#[derive(Clone, Debug, Serialize)]
struct BarsOut {
    version: u32,
    seq: i64,
    updated_ms: i64,
    gap: f32,
    margin_top: f32,
    track_opacity: f32,
    dot_radius: f32,
    dot_colors: Vec<String>,
    items: Vec<BarOut>,
}

pub struct TopBars {
    seq: i64,
    cfg: Value,
    last_key: Option<String>,
}

impl TopBars {
    pub fn new() -> Self {
        Self {
            seq: 0,
            cfg: Value::Null,
            last_key: None,
        }
    }

    pub fn configure(&mut self, cfg: Value) {
        self.cfg = cfg;
    }

    pub fn needed_metrics(cfg: &Value) -> HashSet<String> {
        let mut out = HashSet::new();
        if !enabled(cfg) {
            return out;
        }
        if let Some(arr) = cfg.get("items").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(metric) = item.get("metric").and_then(|v| v.as_str()) {
                    let m = normalize_metric(metric);
                    if matches!(m, "cpu" | "memory" | "battery" | "temperature") {
                        out.insert(m.to_string());
                    }
                }
            }
        }
        out
    }

    pub fn write_if_changed(
        &mut self,
        path: &Path,
        sys: &SystemSnapshot,
        now_ms: i64,
    ) -> Result<bool, String> {
        let cfg = &self.cfg;
        let enabled = enabled(cfg);
        let gap = val_f32(cfg, "gap", 4.0).clamp(0.0, 64.0);
        let margin_top = val_f32(cfg, "margin_top", 4.0).clamp(0.0, 512.0);
        let track_opacity = val_f32(cfg, "track_opacity", 0.22).clamp(0.0, 1.0);
        let dot_radius = val_f32(cfg, "dot_radius", 3.0).clamp(0.0, 32.0);
        let mut items = Vec::new();
        if enabled {
            if let Some(arr) = cfg.get("items").and_then(|v| v.as_array()) {
                for item in arr {
                    if !val_bool(item, "enabled", true) {
                        continue;
                    }
                    let Some(metric_raw) = item.get("metric").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let metric = normalize_metric(metric_raw);
                    let Some(value) = metric_value(metric, sys) else {
                        continue;
                    };
                    let default_low = if metric == "temperature" { 50.0 } else if metric == "cpu" || metric == "memory" { 50.0 } else { 0.0 };
                    let default_high = if metric == "temperature" { 90.0 } else { 100.0 };
                    let low = val_f32(item, "low", default_low);
                    let high = val_f32(item, "high", default_high);
                    let progress = remap_progress(value, low, high);
                    let length = val_f32(item, "length", 120.0).clamp(1.0, 4096.0);
                    let width = val_f32(item, "width", 4.0).clamp(1.0, 128.0);
                    let color = item
                        .get("color")
                        .and_then(|v| v.as_str())
                        .unwrap_or(default_color(metric))
                        .to_string();
                    items.push(BarOut {
                        id: item
                            .get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or(metric)
                            .to_string(),
                        length,
                        width,
                        color,
                        progress,
                    });
                }
            }
        }
        let mut dot_colors: Vec<String> = Vec::new();
        if let Some(arr) = cfg.get("dot_colors").and_then(|v| v.as_array()) {
            for v in arr {
                if let Some(s) = v.as_str() {
                    dot_colors.push(s.to_string());
                }
            }
        }
        if dot_colors.len() < items.len() + 1 {
            let mut derived = Vec::new();
            if !items.is_empty() {
                derived.push(items[0].color.clone());
                for i in 1..items.len() {
                    derived.push(items[i].color.clone());
                }
                derived.push(items[items.len() - 1].color.clone());
            }
            for i in dot_colors.len()..derived.len() {
                dot_colors.push(derived[i].clone());
            }
        }
        dot_colors.truncate(items.len() + 1);
        let key = serde_json::to_string(&(
            gap.to_bits(),
            margin_top.to_bits(),
            track_opacity.to_bits(),
            dot_radius.to_bits(),
            &dot_colors,
            &items,
        ))
        .unwrap_or_default();
        if self.last_key.as_deref() == Some(key.as_str()) {
            return Ok(false);
        }
        self.seq += 1;
        let out = BarsOut {
            version: 1,
            seq: self.seq,
            updated_ms: now_ms,
            gap,
            margin_top,
            track_opacity,
            dot_radius,
            dot_colors,
            items,
        };
        let text = serde_json::to_string(&out).map_err(|e| e.to_string())?;
        write_atomic(path, &text).map_err(|e| e.to_string())?;
        self.last_key = Some(key);
        Ok(true)
    }
}

fn enabled(cfg: &Value) -> bool {
    cfg.is_object() && val_bool(cfg, "enabled", true)
}

fn normalize_metric(s: &str) -> &str {
    match s.trim().to_ascii_lowercase().as_str() {
        "ram" | "mem" => "memory",
        "temp" => "temperature",
        "bat" => "battery",
        other => match other {
            "cpu" => "cpu",
            "memory" => "memory",
            "battery" => "battery",
            "temperature" => "temperature",
            _ => "unknown",
        },
    }
}

fn metric_value(metric: &str, sys: &SystemSnapshot) -> Option<f32> {
    let (available, value) = match metric {
        "cpu" => (sys.cpu.available, sys.cpu.percent),
        "memory" => (sys.memory.available, sys.memory.percent),
        "battery" => (sys.battery.available, sys.battery.percent),
        "temperature" => (sys.temperature.available, sys.temperature.celsius),
        _ => return None,
    };
    available.then_some(value)
}

pub fn remap_progress(value: f32, low: f32, high: f32) -> f32 {
    if high <= low {
        return if value >= high { 1.0 } else { 0.0 };
    }
    ((value - low) / (high - low)).clamp(0.0, 1.0)
}

fn default_color(metric: &str) -> &'static str {
    match metric {
        "cpu" => "#7aa2f7",
        "memory" => "#b48eff",
        "battery" => "#8ce99a",
        "temperature" => "#ffb86c",
        _ => "#ffffff",
    }
}

fn val_f32(cfg: &Value, key: &str, def: f32) -> f32 {
    match cfg.get(key) {
        Some(Value::Number(n)) => n.as_f64().map(|x| x as f32).unwrap_or(def),
        Some(Value::String(s)) => s.parse::<f32>().unwrap_or(def),
        _ => def,
    }
}

fn val_bool(cfg: &Value, key: &str, def: bool) -> bool {
    match cfg.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => matches!(s.as_str(), "true" | "1" | "yes" | "on"),
        _ => def,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::{BatteryInfo, CpuInfo, MemoryInfo, NetworkInfo, TemperatureInfo, VolumeInfo};

    #[test]
    fn progress_mapping_uses_deadzone() {
        assert_eq!(remap_progress(0.0, 50.0, 100.0), 0.0);
        assert_eq!(remap_progress(49.9, 50.0, 100.0), 0.0);
        assert_eq!(remap_progress(50.0, 50.0, 100.0), 0.0);
        assert!((remap_progress(75.0, 50.0, 100.0) - 0.5).abs() < 1e-6);
        assert_eq!(remap_progress(100.0, 50.0, 100.0), 1.0);
        assert_eq!(remap_progress(120.0, 50.0, 100.0), 1.0);
        assert_eq!(remap_progress(50.0, 50.0, 90.0), 0.0);
        assert!((remap_progress(70.0, 50.0, 90.0) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn builds_file_with_row_items() {
        let sys = SystemSnapshot {
            version: 2,
            updated_ms: 1000,
            battery: BatteryInfo { available: true, percent: 88.0, status: "Discharging".into() },
            temperature: TemperatureInfo { available: true, celsius: 70.0 },
            cpu: CpuInfo { available: true, percent: 75.0 },
            memory: MemoryInfo { available: true, percent: 40.0, used_gb: 4.0, total_gb: 16.0 },
            network: NetworkInfo::default(),
            volume: VolumeInfo::default(),
        };
        let cfg = serde_json::json!({
            "enabled": true,
            "gap": 4,
            "margin_top": 6,
            "items": [
                {"metric":"cpu","length":120,"width":4,"color":"#112233","low":50,"high":100},
                {"metric":"memory","length":120,"width":4,"color":"#445566","low":50,"high":100},
                {"metric":"battery","length":120,"width":4,"color":"#778899"},
                {"metric":"temperature","length":120,"width":4,"color":"#aabbcc","low":50,"high":90}
            ]
        });
        assert_eq!(TopBars::needed_metrics(&cfg).len(), 4);
        let mut tb = TopBars::new();
        tb.configure(cfg);
        let dir = std::env::temp_dir().join(format!("meta-shell-top-bars-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("top-bars.json");
        assert!(tb.write_if_changed(&path, &sys, 1234).unwrap());
        assert!(!tb.write_if_changed(&path, &sys, 2000).unwrap());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let items = v["items"].as_array().unwrap();
        assert_eq!(items.len(), 4);
        assert!((items[0]["progress"].as_f64().unwrap() - 0.5).abs() < 1e-6);
        assert_eq!(items[1]["progress"].as_f64().unwrap(), 0.0);
        assert!((items[2]["progress"].as_f64().unwrap() - 0.88).abs() < 1e-6);
        assert!((items[3]["progress"].as_f64().unwrap() - 0.5).abs() < 1e-6);
        assert_eq!(v["gap"].as_f64().unwrap(), 4.0);
        assert_eq!(v["dot_radius"].as_f64().unwrap(), 3.0);
        let dots = v["dot_colors"].as_array().unwrap();
        assert_eq!(dots.len(), 5);
        assert_eq!(dots[0].as_str().unwrap(), "#112233");
        assert_eq!(dots[4].as_str().unwrap(), "#aabbcc");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
