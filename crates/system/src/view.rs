use crate::topbars_view;
use meta_shell_common::color::Color;
use meta_shell_common::config::BackendConfig;
use meta_shell_system::SystemSnapshot;
use serde_json::{json, Map, Value};

pub struct FlagsState {
    pub notifications: u32,
    pub microphone: bool,
}

pub fn build(
    frontend_cfg: &Value,
    backend_cfg: &BackendConfig,
    sys: &SystemSnapshot,
    fresh: bool,
    flags: &FlagsState,
    now_ms: i64,
) -> Value {
    let mut out = json!({
        "version": 1,
        "updated_ms": now_ms,
    });
    let obj = out.as_object_mut().unwrap();
    obj.insert(
        "osd".into(),
        build_osd_system(frontend_cfg, sys, fresh),
    );
    obj.insert(
        "bar".into(),
        build_bar(frontend_cfg, backend_cfg, sys, fresh, flags),
    );
    topbars_view::build(&backend_cfg.top_bars, sys, &mut out);
    out
}

fn build_osd_system(frontend_cfg: &Value, sys: &SystemSnapshot, fresh: bool) -> Value {
    let ui_scale = vf(frontend_cfg, "ui_scale", 1.0);
    let font_family = frontend_cfg
        .get("font_family")
        .and_then(|v| v.as_str())
        .unwrap_or("Sans")
        .to_string();
    let colors = frontend_cfg.get("colors").cloned().unwrap_or(Value::Null);
    let wcfg = frontend_cfg
        .get("widgets")
        .and_then(|w| w.get("system"))
        .cloned()
        .unwrap_or(Value::Null);
    let px = |v: f32| v * ui_scale;
    let size = px(vf(&wcfg, "size", 68.0)).clamp(16.0, 512.0);
    let padding = px(vf(&wcfg, "padding", 5.0)).clamp(0.0, 96.0);
    let gap = px(vf(&wcfg, "row_gap", 2.5)).clamp(0.0, 96.0);
    let row_radius = px(vf(&wcfg, "row_radius", 3.0)).clamp(0.0, 48.0);
    let font_px = px(vf(&wcfg, "font_size", 10.0)).clamp(4.0, 72.0);
    let bg = opt_color(&wcfg, "background")
        .unwrap_or_else(|| cfg_color(&colors, "pill", Color::new(1.0, 1.0, 1.0, 0.08)));
    let track = opt_color(&wcfg, "track_color").unwrap_or(Color::new(1.0, 1.0, 1.0, 0.10));
    let fill = opt_color(&wcfg, "fill_color").unwrap_or_else(|| {
        cfg_color(&colors, "pill_active", Color::new(0xa1 as f32 / 255.0, 0xc0 as f32 / 255.0, 0xeb as f32 / 255.0, 1.0))
            .with_alpha(0.62)
    });
    let text_color = opt_color(&wcfg, "text_color")
        .unwrap_or_else(|| cfg_color(&colors, "text", Color::new(1.0, 1.0, 1.0, 0.92)));
    let pill_border = cfg_color(&colors, "pill_border", Color::new(1.0, 1.0, 1.0, 0.04));
    let mut items: Vec<Value> = Vec::new();
    if let Some(arr) = wcfg.get("items").and_then(|v| v.as_array()) {
        items = arr.clone();
    } else if wcfg.get("items").is_none() {
        for metric in ["battery", "temperature", "cpu", "memory"] {
            items.push(json!({ "metric": metric }));
        }
    }
    let mut parsed = Vec::new();
    for entry in &items {
        let metric = entry.get("metric").and_then(|v| v.as_str()).unwrap_or("");
        let metric = match metric.to_ascii_lowercase().as_str() {
            "battery" | "bat" => "battery",
            "temperature" | "temp" => "temperature",
            "cpu" => "cpu",
            "memory" | "mem" | "ram" => "memory",
            _ => continue,
        };
        let defaults = match metric {
            "battery" => ("B", "%", 0.0, 100.0, 0),
            "temperature" => ("T", "°C", 20.0, 100.0, 0),
            "cpu" => ("C", "%", 0.0, 100.0, 0),
            _ => ("M", "%", 0.0, 100.0, 0),
        };
        let prefix = vs(Some(entry), "prefix", defaults.0);
        let suffix = vs(Some(entry), "suffix", defaults.1);
        let min = vf(entry, "min", defaults.2);
        let mut max = vf(entry, "max", defaults.3);
        if max <= min {
            max = min + 1.0;
        }
        let decimals = vi(entry, "decimals", defaults.4).clamp(0, 3) as usize;
        let (available, value) = if !fresh {
            (false, 0.0)
        } else {
            match metric {
                "battery" => (sys.battery.available, sys.battery.percent),
                "temperature" => (sys.temperature.available, sys.temperature.celsius),
                "cpu" => (sys.cpu.available, sys.cpu.percent),
                _ => (sys.memory.available, sys.memory.percent),
            }
        };
        let ratio = if available {
            ((value - min) / (max - min)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let text = if available {
            format!("{prefix}{value:.decimals$}{suffix}")
        } else {
            "--".to_string()
        };
        parsed.push((text, ratio));
    }
    let inner = (size - 2.0 * padding).max(1.0);
    let n = parsed.len() as f32;
    let row_h = if n > 0.0 {
        ((inner - gap * (n - 1.0)) / n).max(1.0)
    } else {
        1.0
    };
    let rr = row_radius.min(row_h * 0.5).min(inner * 0.5);
    let rows: Vec<Value> = parsed
        .into_iter()
        .map(|(text, value)| {
            json!({
                "text": text,
                "value": value,
                "height": row_h,
                "radius": rr,
            })
        })
        .collect();
    let action = action_from_widget(&wcfg);
    let visible = !rows.is_empty();
    json!({
        "visible": visible,
        "size": size,
        "inner": inner,
        "padding": padding,
        "gap": gap,
        "row_radius": rr,
        "font_family": font_family,
        "font_px": font_px,
        "background": bg.css(),
        "track": track.css(),
        "fill": fill.css(),
        "text_color": text_color.css(),
        "border_width": px(vf(frontend_cfg, "border_width", 1.0)).max(0.0),
        "border_color": pill_border.css(),
        "radius": wcfg
            .get("radius")
            .and_then(|v| v.as_f64())
            .map(|v| px(v as f32))
            .unwrap_or_else(|| px(vf(frontend_cfg, "pill_radius", 13.0)))
            .min(size * 0.5),
        "action": action,
        "rows": rows,
    })
}

fn build_bar(
    _frontend_cfg: &Value,
    backend_cfg: &BackendConfig,
    sys: &SystemSnapshot,
    fresh: bool,
    flags: &FlagsState,
) -> Value {
    let bc = &backend_cfg.bar_content;
    let widgets = bc.get("widgets");
    let net = widgets.and_then(|w| w.get("network"));
    let ncfg = net.unwrap_or(&Value::Null);
    let glyph = net
        .and_then(|w| w.get("glyph"))
        .and_then(|v| v.as_str())
        .unwrap_or("\u{f1eb}")
        .to_string();
    let label = vs(net, "wifi_label", "WLAN");
    let show_label = vb(ncfg, "show_label", false);
    let text = if !sys.network.available || !fresh {
        "--".to_string()
    } else if show_label {
        if !sys.network.connected {
            vs(net, "offline_label", "OFF")
        } else {
            match sys.network.kind.as_str() {
                "ethernet" => vs(net, "ethernet_label", "ETH"),
                _ => label,
            }
        }
    } else {
        glyph
    };
    let network_color = if sys.network.connected && sys.network.available && fresh {
        Value::Null
    } else {
        Value::String("rgba(255,255,255,0.55)".into())
    };

    let fcfg = widgets.and_then(|w| w.get("flags")).cloned().unwrap_or(Value::Null);
    let mut mask = 0u64;
    if flags.microphone {
        mask |= 1;
    }
    if flags.notifications > 0 {
        mask |= 2;
    }
    if sys.volume.available && !sys.volume.muted && sys.volume.percent > 0.0 {
        mask |= 4;
    }
    let hide_when_none = vb(&fcfg, "hide_when_none", false);
    let visible = !(hide_when_none && mask == 0);
    let color = fcfg
        .get("color")
        .and_then(|v| v.as_str())
        .unwrap_or("rgba(255, 95, 109, 0.95)")
        .to_string();
    let font_size = fcfg.get("font_size").and_then(|v| v.as_f64()).unwrap_or(20.0) as f32;

    json!({
        "network": {
            "text": text,
            "color": network_color,
        },
        "flags": {
            "mask": mask,
            "color": color,
            "height": font_size * 1.3,
            "visible": visible,
        },
    })
}

fn cfg_color(colors: &Value, key: &str, def: Color) -> Color {
    colors
        .get(key)
        .and_then(|v| v.as_str())
        .and_then(Color::parse)
        .unwrap_or(def)
}

fn opt_color(cfg: &Value, key: &str) -> Option<Color> {
    cfg.get(key).and_then(|v| v.as_str()).and_then(Color::parse)
}

fn action_from_widget(wcfg: &Value) -> Value {
    let Some(act) = wcfg.get("on_click").and_then(|v| v.as_object()) else {
        return Value::Null;
    };
    let mut out = Map::new();
    if act.get("hide_osd").and_then(|v| v.as_bool()).unwrap_or(false) {
        out.insert("hide_osd".into(), Value::Bool(true));
    }
    if let Some(s) = act.get("socket").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        out.insert("socket".into(), Value::String(s.to_string()));
    }
    if let Some(s) = act.get("message").and_then(|v| v.as_str()) {
        out.insert("message".into(), Value::String(s.to_string()));
    }
    if out.is_empty() {
        Value::Null
    } else {
        Value::Object(out)
    }
}

pub fn vf(v: &Value, key: &str, def: f32) -> f32 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_f64().map(|x| x as f32).unwrap_or(def),
        Some(Value::String(s)) => s.parse::<f32>().unwrap_or(def),
        _ => def,
    }
}

pub fn vi(v: &Value, key: &str, def: i64) -> i64 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|x| x as i64)).unwrap_or(def),
        Some(Value::String(s)) => s.parse::<i64>().unwrap_or(def),
        _ => def,
    }
}

pub fn vb(v: &Value, key: &str, def: bool) -> bool {
    match v.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => matches!(s.as_str(), "true" | "1" | "yes" | "on"),
        _ => def,
    }
}

pub fn vs(v: Option<&Value>, key: &str, def: &str) -> String {
    v.and_then(|v| v.get(key))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| def.to_string())
}
