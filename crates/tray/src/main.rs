use meta_shell_common::color::Color;
use meta_shell_common::config::load_config;
use meta_shell_common::icons::IconResolver;
use meta_shell_common::runtime::{
    config_path, ensure_runtime_dir, frontend_config_path, log, now_ms, read_file_limited,
    write_atomic,
};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;
use system_tray::item::{IconPixmap, Status, StatusNotifierItem};

#[derive(Clone, Debug, Serialize)]
struct TrayItemOut {
    id: String,
    title: String,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    icon_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    icon_name: Option<String>,
}

struct TrayRenderer {
    icons_dir: PathBuf,
    resolver: IconResolver,
    icon_cache: HashMap<String, Option<String>>,
}

impl TrayRenderer {
    fn new(runtime_dir: PathBuf, config_path: &PathBuf) -> Self {
        let icons_dir = runtime_dir.join("tray");
        let _ = fs::create_dir_all(&icons_dir);
        let _ = fs::set_permissions(&icons_dir, fs::Permissions::from_mode(0o700));
        let cfg = load_config(config_path);
        let resolver = IconResolver::new(&runtime_dir, cfg);
        Self {
            icons_dir,
            resolver,
            icon_cache: HashMap::new(),
        }
    }

    fn render_items(&mut self, items: &[(String, StatusNotifierItem)], now_ms: i64, frontend_cfg: &Value) -> (String, String) {
        let mut list: Vec<&(String, StatusNotifierItem)> = items.iter().collect();
        list.sort_by(|a, b| {
            a.1.id
                .cmp(&b.1.id)
                .then_with(|| a.1.title.cmp(&b.1.title))
                .then_with(|| a.0.cmp(&b.0))
        });
        let mut out = Vec::with_capacity(list.len());
        for (dest, item) in list {
            let wants_attention = matches!(item.status, Status::NeedsAttention);
            let pixmap = if wants_attention {
                item.attention_icon_pixmap
                    .as_ref()
                    .or(item.icon_pixmap.as_ref())
            } else {
                item.icon_pixmap.as_ref()
            };
            let icon_name = if wants_attention {
                item.attention_icon_name
                    .clone()
                    .or_else(|| item.icon_name.clone())
            } else {
                item.icon_name.clone()
            };
            let theme_path = item.icon_theme_path.as_deref();
            let icon_path = if let Some(pm) = pixmap.and_then(|list| best_pixmap(list)) {
                let mut ph = 1469598103934665603u64;
                for b in (pm.width as i32).to_le_bytes().iter().chain((pm.height as i32).to_le_bytes().iter()).chain(pm.pixels.iter()) {
                    ph ^= *b as u64;
                    ph = ph.wrapping_mul(1099511628211);
                }
                let key = format!("pm:{}:{}:{:016x}", dest, icon_name.clone().unwrap_or_default(), ph);
                if let Some(cached) = self.icon_cache.get(&key) {
                    cached.clone()
                } else {
                    let rendered = self.write_pixmap_icon(pm, &item.id);
                    self.icon_cache.insert(key, rendered.clone());
                    rendered
                }
            } else if let Some(name) = icon_name.as_deref() {
                let key = format!("name:{}:{}", name, theme_path.unwrap_or(""));
                if let Some(cached) = self.icon_cache.get(&key) {
                    cached.clone()
                } else {
                    let rendered = self.write_named_icon(name, theme_path);
                    self.icon_cache.insert(key, rendered.clone());
                    rendered
                }
            } else {
                None
            };
            out.push(TrayItemOut {
                id: item.id.clone(),
                title: item.title.clone().unwrap_or_default(),
                status: format!("{:?}", item.status),
                icon_path,
                icon_name,
            });
        }
        let key = serde_json::to_string(&out).unwrap_or_else(|_| "[]".into());
        let view = build_view(&out, frontend_cfg, now_ms);
        let json = serde_json::to_string(&view).unwrap_or_else(|_| "{}".into());
        (key, json)
    }

    fn write_pixmap_icon(&self, pm: &IconPixmap, item_id: &str) -> Option<String> {
        let w = pm.width.max(1) as u32;
        let h = pm.height.max(1) as u32;
        let need = (w * h * 4) as usize;
        if pm.pixels.len() < need {
            return None;
        }
        let mut rgba = Vec::with_capacity(need);
        for chunk in pm.pixels[..need].chunks_exact(4) {
            // StatusNotifierItem IconPixmap is ARGB32 in network byte order.
            rgba.push(chunk[1]);
            rgba.push(chunk[2]);
            rgba.push(chunk[3]);
            rgba.push(chunk[0]);
        }
        let img = image::RgbaImage::from_raw(w, h, rgba)?;
        let target = 64u32;
        let img = if w != target || h != target {
            image::imageops::resize(&img, target, target, image::imageops::FilterType::Lanczos3)
        } else {
            img
        };
        let mut hsh = 1469598103934665603u64;
        for b in item_id.as_bytes().iter().chain(pm.pixels.iter()) {
            hsh ^= *b as u64;
            hsh = hsh.wrapping_mul(1099511628211);
        }
        let out = self.icons_dir.join(format!("icon-{:016x}.png", hsh));
        if !out.is_file() {
            let tmp = self.icons_dir.join(format!(".tmp-{}.png", std::process::id()));
            img.save(&tmp).ok()?;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
            fs::rename(&tmp, &out).ok()?;
        }
        Some(out.to_string_lossy().into_owned())
    }

    fn write_named_icon(&self, name: &str, theme_path: Option<&str>) -> Option<String> {
        let px = 64u32;
        let mut hsh = 1469598103934665603u64;
        for b in name.as_bytes() {
            hsh ^= *b as u64;
            hsh = hsh.wrapping_mul(1099511628211);
        }
        let out = self.icons_dir.join(format!("icon-{:016x}.png", hsh));
        if out.is_file() {
            return Some(out.to_string_lossy().into_owned());
        }
        let tint = if name.ends_with("-symbolic") {
            Some([232, 232, 232])
        } else {
            None
        };
        if let Ok(()) = self.resolver.render_named_icon(name, theme_path, px, &out, tint) {
            return Some(out.to_string_lossy().into_owned());
        }
        None
    }
}

fn best_pixmap(list: &[IconPixmap]) -> Option<&IconPixmap> {
    list.iter()
        .filter(|p| p.width > 0 && p.height > 0 && p.pixels.len() >= (p.width as usize * p.height as usize * 4))
        .max_by_key(|p| p.width as i64 * p.height as i64)
}

fn empty_view(now_ms: i64) -> String {
    serde_json::to_string(&json!({
        "version": 1,
        "updated_ms": now_ms,
        "has_items": false,
        "icon": 24.3,
        "gap": 5.4,
        "font_family": "Sans",
        "action": Value::Null,
        "columns": [],
    }))
    .unwrap_or_else(|_| "{}".into())
}

fn build_view(items: &[TrayItemOut], frontend_cfg: &Value, now_ms: i64) -> Value {
    let ui_scale = vf(frontend_cfg, "ui_scale", 1.0);
    let font_family = frontend_cfg
        .get("font_family")
        .and_then(|v| v.as_str())
        .unwrap_or("Sans")
        .to_string();
    let wcfg = frontend_cfg
        .get("widgets")
        .and_then(|w| w.get("tray"))
        .cloned()
        .unwrap_or(Value::Null);
    let rows = vi(&wcfg, "rows", 4).clamp(1, 16) as usize;
    let max_columns = vi(&wcfg, "max_columns", 16).clamp(1, 64) as usize;
    let icon = vf(&wcfg, "icon_size", 18.0).clamp(4.0, 256.0) * ui_scale;
    let gap = vf(&wcfg, "gap", 4.0).clamp(0.0, 64.0) * ui_scale;
    let attention = opt_color(&wcfg, "attention_color")
        .unwrap_or_else(|| Color::new(1.0, 0.42, 0.42, 1.0));
    let fallback = opt_color(&wcfg, "fallback_color")
        .unwrap_or_else(|| Color::new(1.0, 1.0, 1.0, 0.65));
    let n = items.len();
    let cap = rows * max_columns;
    let cells = n.min(cap);
    let overflow = n > cap;
    let show_n = if overflow { cells.saturating_sub(1) } else { cells };
    let cols = cells.div_ceil(rows).max(1);
    let extra = n.saturating_sub(show_n);
    let mut columns: Vec<Value> = Vec::new();
    if n > 0 {
        for col in 0..cols {
            let mut column = Vec::new();
            for row in 0..rows {
                let idx = col * rows + row;
                if idx >= cells {
                    break;
                }
                if overflow && idx == show_n {
                    column.push(json!({
                        "has_icon": false,
                        "is_text": true,
                        "icon": Value::Null,
                        "label": format!("+{extra}"),
                        "bg": fallback.with_alpha(0.16).css(),
                        "radius": ui_scale * 4.0,
                        "color": fallback.css(),
                        "font_size": ui_scale * 10.0,
                    }));
                    continue;
                }
                let it = &items[idx];
                let attention_item = it.status == "NeedsAttention";
                let color = if attention_item { attention } else { fallback };
                if let Some(path) = it.icon_path.as_deref().filter(|s| !s.is_empty()) {
                    column.push(json!({
                        "has_icon": true,
                        "is_text": false,
                        "icon": path,
                        "label": "",
                        "bg": if attention_item { attention.with_alpha(0.22).css() } else { "rgba(0, 0, 0, 0)".to_string() },
                        "radius": ui_scale * 4.0,
                        "color": color.css(),
                        "font_size": ui_scale * 11.0,
                    }));
                } else {
                    let label = it
                        .id
                        .chars()
                        .next()
                        .map(|c| c.to_uppercase().to_string())
                        .unwrap_or_default();
                    column.push(json!({
                        "has_icon": false,
                        "is_text": true,
                        "icon": Value::Null,
                        "label": label,
                        "bg": color.with_alpha(color.a * 0.28).css(),
                        "radius": icon * 0.22,
                        "color": color.css(),
                        "font_size": ui_scale * 11.0,
                    }));
                }
            }
            columns.push(Value::Array(column));
        }
    }
    json!({
        "version": 1,
        "updated_ms": now_ms,
        "has_items": n > 0,
        "icon": icon,
        "gap": gap,
        "font_family": font_family,
        "action": action_from_widget(&wcfg),
        "columns": columns,
    })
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

fn opt_color(cfg: &Value, key: &str) -> Option<Color> {
    cfg.get(key).and_then(|v| v.as_str()).and_then(Color::parse)
}

fn vf(v: &Value, key: &str, def: f32) -> f32 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_f64().map(|x| x as f32).unwrap_or(def),
        Some(Value::String(s)) => s.parse::<f32>().unwrap_or(def),
        _ => def,
    }
}

fn vi(v: &Value, key: &str, def: i64) -> i64 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|x| x as i64)).unwrap_or(def),
        Some(Value::String(s)) => s.parse::<i64>().unwrap_or(def),
        _ => def,
    }
}

fn main() {
    let runtime_dir = ensure_runtime_dir().unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    run(runtime_dir, config_path());
}

fn run(runtime_dir: PathBuf, config_path: PathBuf) {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            log(&format!("tray runtime failed: {e}"));
            return;
        }
    };
    rt.block_on(async move {
        let tray_path = runtime_dir.join("data-tray.json");
        let frontend_path = frontend_config_path();
        let client = match system_tray::client::Client::new().await {
            Ok(c) => c,
            Err(e) => {
                log(&format!("tray SNI init failed: {e}"));
                let _ = fs::set_permissions(
                    &runtime_dir,
                    fs::Permissions::from_mode(0o700),
                );
                let _ = write_atomic(&tray_path, &empty_view(now_ms()));
                return;
            }
        };
        let mut renderer = TrayRenderer::new(runtime_dir.clone(), &config_path);
        let mut last_key = String::new();
        loop {
            tokio::time::sleep(Duration::from_millis(400)).await;
            let snapshot: Vec<(String, StatusNotifierItem)> = {
                let map = client.items();
                let guard = match map.lock() {
                    Ok(g) => g,
                    Err(_) => continue,
                };
                guard
                    .iter()
                    .map(|(dest, (item, _menu))| (dest.clone(), item.clone()))
                    .collect()
            };
            let frontend_cfg: Value = read_file_limited(&frontend_path, 2 * 1024 * 1024)
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or(Value::Null);
            let (items_key, json) = renderer.render_items(&snapshot, now_ms(), &frontend_cfg);
            let key = format!("{items_key}|{frontend_cfg}");
            if key != last_key {
                if let Err(e) = write_atomic(&tray_path, &json) {
                    log(&format!("write data-tray.json failed: {e}"));
                } else {
                    last_key = key;
                }
            }
        }
    });
}
