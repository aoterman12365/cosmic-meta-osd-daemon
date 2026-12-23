use meta_shell_system::SystemSnapshot;
use serde_json::{json, Value};

pub fn build(cfg: &Value, sys: &SystemSnapshot, out: &mut Value) {
    let enabled = cfg.is_object() && vb(cfg, "enabled", true);
    let gap = vf(cfg, "gap", 4.0).clamp(0.0, 64.0);
    let margin_top = vf(cfg, "margin_top", 4.0).clamp(0.0, 512.0);
    let track_opacity = vf(cfg, "track_opacity", 0.22).clamp(0.0, 1.0);
    let dot_radius = vf(cfg, "dot_radius", 3.0).clamp(0.0, 32.0);
    let mut items = Vec::new();
    if enabled {
        if let Some(arr) = cfg.get("items").and_then(|v| v.as_array()) {
            for item in arr {
                if !vb(item, "enabled", true) {
                    continue;
                }
                let Some(metric_raw) = item.get("metric").and_then(|v| v.as_str()) else {
                    continue;
                };
                let metric = normalize_metric(metric_raw);
                let Some(value) = metric_value(metric, sys) else {
                    continue;
                };
                let default_low = if metric == "cpu" || metric == "memory" || metric == "temperature" {
                    50.0
                } else {
                    0.0
                };
                let default_high = if metric == "temperature" { 90.0 } else { 100.0 };
                let low = vf(item, "low", default_low);
                let high = vf(item, "high", default_high);
                let progress = remap_progress(value, low, high);
                let length = vf(item, "length", 120.0).clamp(1.0, 4096.0);
                let width = vf(item, "width", 4.0).clamp(1.0, 128.0);
                let color = item
                    .get("color")
                    .and_then(|v| v.as_str())
                    .unwrap_or(default_color(metric))
                    .to_string();
                items.push(json!({
                    "id": item.get("id").and_then(|v| v.as_str()).unwrap_or(metric),
                    "length": length,
                    "width": width,
                    "color": color,
                    "progress": progress,
                }));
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
            derived.push(items[0]["color"].as_str().unwrap_or("#ffffff").to_string());
            for i in 1..items.len() {
                derived.push(items[i]["color"].as_str().unwrap_or("#ffffff").to_string());
            }
            derived.push(items[items.len() - 1]["color"].as_str().unwrap_or("#ffffff").to_string());
        }
        for i in dot_colors.len()..derived.len() {
            dot_colors.push(derived[i].clone());
        }
    }
    dot_colors.truncate(items.len() + 1);
    out.as_object_mut().unwrap().insert(
        "topbars".into(),
        json!({
            "gap": gap,
            "margin_top": margin_top,
            "track_opacity": track_opacity,
            "dot_radius": dot_radius,
            "dot_colors": dot_colors,
            "items": items,
        }),
    );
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

fn vf(v: &Value, key: &str, def: f32) -> f32 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_f64().map(|x| x as f32).unwrap_or(def),
        Some(Value::String(s)) => s.parse::<f32>().unwrap_or(def),
        _ => def,
    }
}

fn vb(v: &Value, key: &str, def: bool) -> bool {
    match v.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => matches!(s.as_str(), "true" | "1" | "yes" | "on"),
        _ => def,
    }
}

