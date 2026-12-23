use crate::color::Color;
use meta_shell_common::state::Snapshot;
use meta_shell_system::SystemSnapshot;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct Colors {
    pub background: Color,
    pub border: Color,
    pub pill: Color,
    pub pill_border: Color,
    pub pill_active: Color,
    pub pill_active_border: Color,
    pub urgent: Color,
    pub text: Color,
    pub text_active: Color,
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            background: Color::new(18.0 / 255.0, 19.0 / 255.0, 24.0 / 255.0, 0.88),
            border: Color::new(1.0, 1.0, 1.0, 0.10),
            pill: Color::new(1.0, 1.0, 1.0, 0.08),
            pill_border: Color::new(1.0, 1.0, 1.0, 0.04),
            pill_active: Color::new(0xa1 as f32 / 255.0, 0xc0 as f32 / 255.0, 0xeb as f32 / 255.0, 1.0),
            pill_active_border: Color::new(1.0, 1.0, 1.0, 0.30),
            urgent: Color::new(0xe0 as f32 / 255.0, 0x6c as f32 / 255.0, 0x75 as f32 / 255.0, 1.0),
            text: Color::new(1.0, 1.0, 1.0, 0.92),
            text_active: Color::new(0x12 as f32 / 255.0, 0x14 as f32 / 255.0, 0x1a as f32 / 255.0, 1.0),
        }
    }
}

#[derive(Clone, Debug)]
pub struct GenConfig {
    pub ui_scale: f32,
    pub font_family: String,
    pub icon_size: f32,
    pub max_icons: usize,
    pub number_font_size: f32,
    pub more_font_size: f32,
    pub padding_x: f32,
    pub padding_y: f32,
    pub pill_padding_x: f32,
    pub pill_padding_y: f32,
    pub pill_gap: f32,
    pub item_gap: f32,
    pub osd_radius: f32,
    pub pill_radius: f32,
    pub border_width: f32,
    pub minimized_opacity: f32,
    pub colors: Colors,
    pub layout: Vec<String>,
    pub widgets: Map<String, Value>,
}

impl Default for GenConfig {
    fn default() -> Self {
        Self {
            ui_scale: 1.0,
            font_family: "Sans".into(),
            icon_size: 22.0,
            max_icons: 5,
            number_font_size: 15.0,
            more_font_size: 11.0,
            padding_x: 10.0,
            padding_y: 8.0,
            pill_padding_x: 10.0,
            pill_padding_y: 5.0,
            pill_gap: 6.0,
            item_gap: 5.0,
            osd_radius: 18.0,
            pill_radius: 13.0,
            border_width: 1.0,
            minimized_opacity: 0.45,
            colors: Colors::default(),
            layout: vec![
                "system".into(),
                "separator".into(),
                "workspaces".into(),
                "separator".into(),
                "tray".into(),
                "separator".into(),
                "media".into(),
            ],
            widgets: Map::new(),
        }
    }
}

impl GenConfig {
    pub fn parse(text: &str) -> Self {
        let root: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        let mut c = Self::default();
        c.ui_scale = vf(&root, "ui_scale", c.ui_scale);
        if let Some(s) = root.get("font_family").and_then(|v| v.as_str()) {
            c.font_family = s.to_string();
        }
        c.icon_size = vf(&root, "icon_size", c.icon_size);
        c.max_icons = vi(&root, "max_icons", c.max_icons as i64).max(0) as usize;
        c.number_font_size = vf(&root, "number_font_size", c.number_font_size);
        c.more_font_size = vf(&root, "more_font_size", c.more_font_size);
        c.padding_x = vf(&root, "padding_x", c.padding_x);
        c.padding_y = vf(&root, "padding_y", c.padding_y);
        c.pill_padding_x = vf(&root, "pill_padding_x", c.pill_padding_x);
        c.pill_padding_y = vf(&root, "pill_padding_y", c.pill_padding_y);
        c.pill_gap = vf(&root, "pill_gap", c.pill_gap);
        c.item_gap = vf(&root, "item_gap", c.item_gap);
        c.osd_radius = vf(&root, "osd_radius", c.osd_radius);
        c.pill_radius = vf(&root, "pill_radius", c.pill_radius);
        c.border_width = vf(&root, "border_width", c.border_width);
        c.minimized_opacity = vf(&root, "minimized_opacity", c.minimized_opacity);
        if let Some(colors) = root.get("colors") {
            let set = |key: &str, dst: &mut Color| {
                if let Some(s) = colors.get(key).and_then(|v| v.as_str()) {
                    if let Some(col) = Color::parse(s) {
                        *dst = col;
                    }
                }
            };
            set("background", &mut c.colors.background);
            set("border", &mut c.colors.border);
            set("pill", &mut c.colors.pill);
            set("pill_border", &mut c.colors.pill_border);
            set("pill_active", &mut c.colors.pill_active);
            set("pill_active_border", &mut c.colors.pill_active_border);
            set("urgent", &mut c.colors.urgent);
            set("text", &mut c.colors.text);
            set("text_active", &mut c.colors.text_active);
        }
        if let Some(arr) = root.get("layout").and_then(|v| v.as_array()) {
            let list: Vec<String> = arr
                .iter()
                .filter_map(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if !list.is_empty() {
                c.layout = list;
            }
        }
        if let Some(obj) = root.get("widgets").and_then(|v| v.as_object()) {
            c.widgets = obj.clone();
        }
        c
    }

    pub fn px(&self, v: f32) -> f32 {
        v * self.ui_scale
    }

    pub fn widget_cfg(&self, name: &str) -> Option<&Value> {
        if let Some(v) = self.widgets.get(name) {
            return Some(v);
        }
        let base = name.split(':').next().unwrap_or(name);
        if base != name {
            return self.widgets.get(base);
        }
        None
    }
}

#[derive(Clone, Debug, Default)]
pub struct Icons {
    pub icons: HashMap<String, String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct TrayItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub icon_path: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct TrayFile {
    #[serde(default)]
    pub items: Vec<TrayItem>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct MediaFile {
    #[serde(default)]
    pub has_media: bool,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artists: Vec<String>,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub art_path: Option<String>,
    #[serde(default)]
    pub palette: Vec<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub length_us: i64,
    #[serde(default)]
    pub position_us: i64,
    #[serde(default)]
    pub visualizer: Vec<f32>,
}

impl Icons {
    pub fn parse(text: &str) -> Self {
        let root: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        let mut icons = HashMap::new();
        if let Some(obj) = root.get("icons").and_then(|v| v.as_object()) {
            for (k, v) in obj {
                if let Some(s) = v.as_str() {
                    icons.insert(k.clone(), s.to_string());
                }
            }
        }
        Self { icons }
    }
}

pub struct OsdData<'a> {
    pub cfg: &'a GenConfig,
    pub state: &'a Snapshot,
    pub system: &'a SystemSnapshot,
    pub system_fresh: bool,
    pub tray: Option<&'a TrayFile>,
    pub icons: &'a Icons,
    pub media: Option<&'a MediaFile>,
}

pub fn build_root(data: &OsdData<'_>) -> Option<Value> {
    let cfg = data.cfg;
    let mut raw: Vec<(bool, Option<Value>)> = Vec::new();
    for entry in &cfg.layout {
        let base = entry.split(':').next().unwrap_or(entry);
        let wcfg = cfg.widget_cfg(entry);
        let node = match base {
            "system" => build_system(cfg, wcfg, data.system, data.system_fresh),
            "separator" => build_separator(cfg, wcfg),
            "workspaces" => build_workspaces(cfg, wcfg, data),
            "tray" => build_tray(cfg, wcfg, data),
            "media" => build_media(cfg, wcfg, data),
            _ => None,
        };
        raw.push((base == "separator", node));
    }
    let mut nodes: Vec<Value> = Vec::new();
    let first = raw
        .iter()
        .position(|(sep, node)| !*sep && node.is_some())?;
    let last = raw
        .iter()
        .rposition(|(sep, node)| !*sep && node.is_some())?;
    let mut prev_sep = false;
    for (i, (sep, node)) in raw.into_iter().enumerate() {
        if i < first || i > last {
            continue;
        }
        if sep {
            if node.is_some() && !prev_sep {
                nodes.push(node.unwrap());
                prev_sep = true;
            }
        } else if let Some(node) = node {
            nodes.push(node);
            prev_sep = false;
        }
    }
    if nodes.is_empty() {
        return None;
    }
    Some(json!({
        "type": "Panel",
        "layout": "row",
        "align": "center",
        "padding_x": cfg.px(cfg.padding_x),
        "padding_y": cfg.px(cfg.padding_y),
        "spacing": cfg.px(cfg.pill_gap),
        "background": cfg.colors.background.css(),
        "radius": cfg.px(cfg.osd_radius),
        "border_width": cfg.px(cfg.border_width),
        "border_color": cfg.colors.border.css(),
        "children": nodes,
    }))
}

fn widget_action(wcfg: Option<&Value>) -> Option<Value> {
    let act = wcfg?.get("on_click")?.as_object()?;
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
        None
    } else {
        Some(Value::Object(out))
    }
}

fn add_action(node: &mut Value, action: Option<Value>) {
    if let (Some(obj), Some(act)) = (node.as_object_mut(), action) {
        obj.insert("action".into(), act);
    }
}

fn workspace_action(payload: Value) -> Value {
    json!({ "socket": "workspaces.sock", "payload": payload })
}

fn build_system(
    cfg: &GenConfig,
    wcfg: Option<&Value>,
    sys: &SystemSnapshot,
    fresh: bool,
) -> Option<Value> {
    let size = cfg.px(vf(wcfg.unwrap_or(&Value::Null), "size", 68.0)).clamp(16.0, 512.0);
    let padding = cfg.px(vf(wcfg.unwrap_or(&Value::Null), "padding", 5.0)).clamp(0.0, 96.0);
    let gap = cfg.px(vf(wcfg.unwrap_or(&Value::Null), "row_gap", 2.5)).clamp(0.0, 96.0);
    let row_radius = cfg.px(vf(wcfg.unwrap_or(&Value::Null), "row_radius", 3.0)).clamp(0.0, 48.0);
    let font_px = cfg.px(vf(wcfg.unwrap_or(&Value::Null), "font_size", 10.0)).clamp(4.0, 72.0);

    let mut items: Vec<Value> = Vec::new();
    if let Some(arr) = wcfg.and_then(|v| v.get("items")).and_then(|v| v.as_array()) {
        items = arr.clone();
    } else if wcfg.and_then(|v| v.get("items")).is_none() {
        for metric in ["battery", "temperature", "cpu", "memory"] {
            items.push(json!({"metric": metric}));
        }
    }
    if items.is_empty() {
        return None;
    }

    let mut list = Vec::new();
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
        list.push((metric, text, ratio));
    }
    if list.is_empty() {
        return None;
    }

    let inner = (size - 2.0 * padding).max(1.0);
    let n = list.len() as f32;
    let row_h = ((inner - gap * (n - 1.0)) / n).max(1.0);
    let rr = row_radius.min(row_h * 0.5).min(inner * 0.5);
    let bg = wcfg
        .and_then(|v| v.get("background"))
        .and_then(|v| v.as_str())
        .and_then(Color::parse)
        .unwrap_or(cfg.colors.pill);
    let track = wcfg
        .and_then(|v| v.get("track_color"))
        .and_then(|v| v.as_str())
        .and_then(Color::parse)
        .unwrap_or(Color::new(1.0, 1.0, 1.0, 0.10));
    let fill = wcfg
        .and_then(|v| v.get("fill_color"))
        .and_then(|v| v.as_str())
        .and_then(Color::parse)
        .unwrap_or_else(|| cfg.colors.pill_active.with_alpha(0.62));
    let text_color = wcfg
        .and_then(|v| v.get("text_color"))
        .and_then(|v| v.as_str())
        .and_then(Color::parse)
        .unwrap_or(cfg.colors.text);
    let radius = wcfg
        .and_then(|v| v.get("radius"))
        .and_then(|v| v.as_f64())
        .map(|v| cfg.px(v as f32))
        .unwrap_or_else(|| cfg.px(cfg.pill_radius))
        .min(size * 0.5);

    let mut rows = Vec::new();
    for (_metric, text, ratio) in list {
        let bar = json!({
            "type": "Bar",
            "width": inner,
            "height": row_h,
            "value": ratio,
            "color": fill.css(),
            "track_color": track.css(),
            "radius": rr,
        });
        let label = json!({
            "type": "Text",
            "text": text,
            "font_family": cfg.font_family,
            "font_size": font_px,
            "font_weight": 600,
            "color": text_color.css(),
            "text_align": "center",
            "height": row_h,
            "width": inner,
            "text_valign": "line",
        });
        rows.push(json!({
            "type": "Stack",
            "width": inner,
            "height": row_h,
            "align": "center",
            "justify": "center",
            "children": [bar, label],
        }));
    }
    let mut node = json!({
        "type": "Panel",
        "layout": "column",
        "width": size,
        "height": size,
        "padding_x": padding,
        "padding_y": padding,
        "spacing": gap,
        "background": bg.css(),
        "radius": radius,
        "border_width": cfg.px(cfg.border_width),
        "border_color": cfg.colors.pill_border.css(),
        "children": rows,
    });
    add_action(&mut node, widget_action(wcfg));
    Some(node)
}

fn build_separator(cfg: &GenConfig, wcfg: Option<&Value>) -> Option<Value> {
    let w = wcfg.unwrap_or(&Value::Null);
    let spacing = cfg.px(vf(w, "spacing", 9.0)).clamp(0.0, 96.0);
    let line_width = cfg.px(vf(w, "line_width", 1.0)).clamp(0.0, 16.0);
    let height_fraction = vf(w, "height_fraction", 0.56).clamp(0.0, 1.0);
    let alpha = vf(w, "alpha", 0.55).clamp(0.0, 1.0);
    if line_width <= 0.0 || height_fraction <= 0.0 {
        return None;
    }
    let mut color = w
        .get("color")
        .and_then(|v| v.as_str())
        .and_then(Color::parse)
        .unwrap_or_else(|| {
            let mut c = cfg.colors.border;
            c.a = (c.a.max(0.10) * alpha / 0.55).clamp(0.0, 1.0);
            c
        });
    if w.get("color").and_then(|v| v.as_str()).is_some() {
        color.a *= alpha;
    }
    Some(json!({
        "type": "Stack",
        "width": spacing,
        "height_fraction": height_fraction,
        "align": "center",
        "children": [{
            "type": "Rectangle",
            "width": line_width,
            "height_fraction": 1.0,
            "background": color.css(),
            "radius": line_width * 0.5,
        }],
    }))
}

fn icon_for<'a>(icons: &'a Icons, app_id: &str) -> Option<&'a str> {
    icons.icons.get(app_id).map(|s| s.as_str())
}

fn build_workspaces(cfg: &GenConfig, wcfg: Option<&Value>, data: &OsdData<'_>) -> Option<Value> {
    let w = wcfg.unwrap_or(&Value::Null);
    let icon_scale = vf(w, "icon_scale", 1.6).clamp(0.5, 4.0);
    let number_gap = cfg.px(vf(w, "number_gap", 2.0)).clamp(0.0, 64.0);
    let show_divider = vb(Some(w), "show_divider", true);
    let divider_width = cfg.px(vf(w, "divider_width", 0.5)).clamp(0.0, 16.0);
    let divider_alpha = vf(w, "divider_alpha", 0.24).clamp(0.0, 1.0);
    let divider_color = w
        .get("divider_color")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .and_then(Color::parse);
    let focus_bg = w
        .get("focus_bg_color")
        .or_else(|| w.get("focused_bg_color"))
        .or_else(|| w.get("focus_bg"))
        .and_then(|v| v.as_str())
        .and_then(Color::parse)
        .unwrap_or_else(|| Color::new(0xa1 as f32 / 255.0, 0xc0 as f32 / 255.0, 0xeb as f32 / 255.0, 0.24));
    let focus_border = w
        .get("focus_border_color")
        .or_else(|| w.get("focused_border_color"))
        .or_else(|| w.get("focus_border"))
        .and_then(|v| v.as_str())
        .and_then(Color::parse)
        .unwrap_or_else(|| Color::new(0xa1 as f32 / 255.0, 0xc0 as f32 / 255.0, 0xeb as f32 / 255.0, 1.0));
    let label_mode = vs(Some(w), "label_mode", "name").to_ascii_lowercase();
    let label_sep = vs(Some(w), "label_separator", " ");
    let empty_cfg = w.get("empty_workspace");
    let empty_enabled = vb(empty_cfg, "enabled", true);
    let empty_bg = empty_cfg
        .and_then(|v| v.get("bg_color"))
        .and_then(|v| v.as_str())
        .and_then(Color::parse)
        .unwrap_or_else(|| cfg.colors.text.with_alpha(0.05));
    let empty_border = empty_cfg
        .and_then(|v| v.get("border_color"))
        .and_then(|v| v.as_str())
        .and_then(Color::parse)
        .unwrap_or_else(|| cfg.colors.text.with_alpha(0.30));

    let icon_l = cfg.px(cfg.icon_size) * icon_scale;
    let num_px = cfg.px(cfg.number_font_size);
    let more_px = cfg.px(cfg.more_font_size);
    let pad_x = cfg.px(cfg.pill_padding_x);
    let pad_y = cfg.px(cfg.pill_padding_y);
    let item_gap = cfg.px(cfg.item_gap);
    let pill_gap = cfg.px(cfg.pill_gap);
    let pill_r = cfg.px(cfg.pill_radius);
    let border_w = cfg.px(cfg.border_width);

    let mut ordered: Vec<(usize, &meta_shell_common::state::WorkspaceInfo)> = data
        .state
        .workspaces
        .iter()
        .enumerate()
        .filter(|(_, ws)| !ws.hidden)
        .collect();
    ordered.sort_by_key(|(i, ws)| (if ws.index > 0 { ws.index } else { *i as i64 + 1 }, *i));

    if ordered.is_empty() {
        let mut node = json!({
            "type": "Panel",
            "layout": "column",
            "padding_x": pad_x,
            "padding_y": pad_y,
            "background": cfg.colors.pill.css(),
            "radius": pill_r,
            "border_width": border_w,
            "border_color": cfg.colors.pill_border.css(),
            "children": [{
                "type": "Text",
                "text": "…",
                "font_family": cfg.font_family,
                "font_size": num_px,
                "font_weight": 700,
                "color": cfg.colors.text.css(),
                "text_align": "center",
            }],
        });
        add_action(&mut node, widget_action(wcfg));
        return Some(node);
    }

    let mut pills = Vec::new();
    for (i, ws) in ordered {
        let ws_active = ws.active;
        let index = if ws.index > 0 { ws.index } else { i as i64 + 1 };
        let name = ws.name.trim();
        let idx = index.to_string();
        let label = match label_mode.as_str() {
            "index" | "number" => idx.clone(),
            "both" => {
                if name.is_empty() || name == idx {
                    idx.clone()
                } else {
                    format!("{idx}{label_sep}{name}")
                }
            }
            _ => {
                if name.is_empty() {
                    idx.clone()
                } else {
                    name.to_string()
                }
            }
        };
        let mut windows: Vec<&meta_shell_common::state::WindowInfo> = ws.windows.iter().collect();
        let total = windows.len();
        if total > cfg.max_icons {
            if let Some(pos) = windows
                .iter()
                .position(|w| ws_active && w.activated)
            {
                if pos >= cfg.max_icons {
                    let last = cfg.max_icons.saturating_sub(1);
                    windows.swap(pos, last);
                }
            }
            windows.truncate(cfg.max_icons);
        }
        let overflow = total.saturating_sub(windows.len());

        let mut row_children = Vec::new();
        for win in &windows {
            let app = if win.app_id.is_empty() {
                "unknown"
            } else {
                win.app_id.as_str()
            };
            let focused = ws_active && win.activated;
            let mut cell = if let Some(path) = icon_for(data.icons, app) {
                json!({
                    "type": "Stack",
                    "width": icon_l,
                    "height": icon_l,
                    "align": "center",
                    "justify": "center",
                    "children": [{
                        "type": "Image",
                        "src": path,
                        "width": icon_l,
                        "height": icon_l,
                        "fit": "contain",
                    }],
                })
            } else {
                json!({
                    "type": "Panel",
                    "width": icon_l,
                    "height": icon_l,
                    "radius": cfg.px(5.0),
                    "background": cfg.colors.text.with_alpha(if win.minimized { 0.12 } else { 0.22 }).css(),
                })
            };
            if focused {
                if let Some(obj) = cell.as_object_mut() {
                    obj.insert("background".into(), Value::String(focus_bg.css()));
                    obj.insert("radius".into(), json!(cfg.px(8.0)));
                    obj.insert("border_width".into(), json!(cfg.px(1.2).max(1.0)));
                    obj.insert("border_color".into(), Value::String(focus_border.css()));
                }
            }
            if win.minimized {
                cell.as_object_mut()
                    .unwrap()
                    .insert("opacity".into(), json!(cfg.minimized_opacity));
            }
            if !win.id.is_empty() {
                add_action(
                    &mut cell,
                    Some(workspace_action(json!({
                        "action": "focus_window",
                        "id": win.id,
                    }))),
                );
            }
            row_children.push(cell);
        }
        if overflow > 0 {
            row_children.push(json!({
                "type": "Text",
                "text": format!("+{overflow}"),
                "font_family": cfg.font_family,
                "font_size": more_px,
                "font_weight": 400,
                "color": cfg.colors.text.css(),
                "text_align": "center",
            }));
        }

        let empty = windows.is_empty() && overflow == 0;
        let mut column_children = vec![json!({
            "type": "Text",
            "text": label,
            "font_family": cfg.font_family,
            "font_size": num_px,
            "font_weight": 700,
            "color": cfg.colors.text.css(),
            "text_align": "center",
        })];
        if show_divider {
            let mut line_color = divider_color.unwrap_or_else(|| {
                cfg.colors.text.with_alpha(divider_alpha * cfg.colors.text.a)
            });
            if divider_color.is_some() {
                line_color.a *= divider_alpha;
            }
            let h = divider_width.max(0.5);
            column_children.push(json!({
                "type": "Rectangle",
                "align_self": "stretch",
                "height": h,
                "background": line_color.css(),
                "radius": h * 0.5,
            }));
        }
        if empty {
            if empty_enabled {
                let placeholder_w = (icon_l * 0.5).max(3.0);
                column_children.push(json!({
                    "type": "Spacer",
                    "grow": 1.0,
                }));
                column_children.push(json!({
                    "type": "Panel",
                    "align_self": "center",
                    "width": placeholder_w,
                    "height": icon_l,
                    "radius": placeholder_w * 0.5,
                    "background": empty_bg.css(),
                    "border_width": cfg.px(1.1).max(1.0),
                    "border_color": empty_border.css(),
                }));
                column_children.push(json!({
                    "type": "Spacer",
                    "grow": 1.0,
                }));
            }
        } else {
            column_children.push(json!({ "type": "Spacer", "grow": 1.0 }));
            let mut row = json!({
                "type": "Row",
                "align_self": "center",
                "spacing": item_gap,
                "align": "center",
                "children": row_children,
            });
            if empty {
                add_action(&mut row, widget_action(wcfg));
            }
            column_children.push(row);
            column_children.push(json!({ "type": "Spacer", "grow": 1.0 }));
        }
        let mut pill = json!({
            "type": "Panel",
            "layout": "column",
            "align_self": "stretch",
            "align": "center",
            "padding_x": pad_x,
            "padding_y": pad_y,
            "spacing": number_gap,
            "background": cfg.colors.pill.css(),
            "radius": pill_r,
            "border_width": border_w,
            "border_color": if ws.urgent { cfg.colors.urgent.css() } else { cfg.colors.pill_border.css() },
            "children": column_children,
        });
        if empty && empty_enabled {
            add_action(
                &mut pill,
                Some(workspace_action(json!({
                    "action": "activate_workspace",
                    "id": ws.id,
                    "name": ws.name,
                }))),
            );
        }
        pills.push(pill);
    }

    if pills.is_empty() {
        return None;
    }
    Some(json!({
        "type": "Row",
        "spacing": pill_gap,
        "align": "center",
        "children": pills,
    }))
}

fn build_tray(cfg: &GenConfig, wcfg: Option<&Value>, data: &OsdData<'_>) -> Option<Value> {
    let tray = data.tray?;
    let n = tray.items.len();
    if n == 0 {
        return None;
    }
    let w = wcfg.unwrap_or(&Value::Null);
    let rows = vi(w, "rows", 4).clamp(1, 16) as usize;
    let max_columns = vi(w, "max_columns", 16).clamp(1, 64) as usize;
    let icon = cfg.px(vf(w, "icon_size", 18.0)).clamp(4.0, 256.0);
    let gap = cfg.px(vf(w, "gap", 4.0)).clamp(0.0, 64.0);
    let attention = w
        .get("attention_color")
        .and_then(|v| v.as_str())
        .and_then(Color::parse)
        .unwrap_or_else(|| Color::new(1.0, 0.42, 0.42, 1.0));
    let fallback = w
        .get("fallback_color")
        .and_then(|v| v.as_str())
        .and_then(Color::parse)
        .unwrap_or_else(|| Color::new(1.0, 1.0, 1.0, 0.65));

    let cap = rows * max_columns;
    let cells = n.min(cap);
    let overflow = n > cap;
    let show_n = if overflow { cells.saturating_sub(1) } else { cells };
    let used_rows = cells.min(rows).max(1);
    let cols = cells.div_ceil(rows).max(1);
    let extra = n.saturating_sub(show_n);

    let mut columns = Vec::new();
    for col in 0..cols {
        let mut children = Vec::new();
        for row in 0..rows {
            let idx = col * rows + row;
            if idx >= cells {
                break;
            }
            if overflow && idx == show_n {
                children.push(json!({
                    "type": "Stack",
                    "width": icon,
                    "height": icon,
                    "align": "center",
                    "justify": "center",
                    "background": fallback.with_alpha(0.16).css(),
                    "radius": cfg.px(4.0),
                    "children": [{
                        "type": "Text",
                        "text": format!("+{extra}"),
                        "font_family": cfg.font_family,
                        "font_size": cfg.px(10.0),
                        "font_weight": 600,
                        "color": fallback.css(),
                        "text_align": "center",
                    }],
                }));
                continue;
            }
            let it = &tray.items[idx];
            let needs_attention = it.status == "NeedsAttention";
            let mut stack = json!({
                "type": "Stack",
                "width": icon,
                "height": icon,
                "align": "center",
                "justify": "center",
            });
            if needs_attention {
                let obj = stack.as_object_mut().unwrap();
                obj.insert("background".into(), Value::String(attention.with_alpha(0.22).css()));
                obj.insert("radius".into(), json!(cfg.px(4.0)));
            }
            let child = if let Some(path) = it.icon_path.as_deref().filter(|s| !s.is_empty()) {
                json!({
                    "type": "Image",
                    "src": path,
                    "width": icon,
                    "height": icon,
                    "fit": "contain",
                })
            } else {
                let color = if needs_attention { attention } else { fallback };
                let label = it
                    .id
                    .chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_default();
                json!({
                    "type": "Stack",
                    "width": icon,
                    "height": icon,
                    "align": "center",
                    "justify": "center",
                    "background": color.with_alpha(color.a * 0.28).css(),
                    "radius": icon * 0.22,
                    "children": [{
                        "type": "Text",
                        "text": label,
                        "font_family": cfg.font_family,
                        "font_size": cfg.px(11.0),
                        "font_weight": 600,
                        "color": color.css(),
                        "text_align": "center",
                    }],
                })
            };
            stack.as_object_mut().unwrap().insert("children".into(), Value::Array(vec![child]));
            children.push(stack);
        }
        columns.push(json!({
            "type": "Column",
            "spacing": gap,
            "children": children,
        }));
    }
    let _ = used_rows;
    let mut node = json!({
        "type": "Row",
        "spacing": gap,
        "align": "start",
        "children": columns,
    });
    add_action(&mut node, widget_action(wcfg));
    Some(node)
}

fn media_text_color(w: &Value, key: &str, fallback: Color, alpha_factor: f32) -> Color {
    w.get(key)
        .and_then(|v| v.as_str())
        .and_then(Color::parse)
        .unwrap_or_else(|| fallback.with_alpha(fallback.a * alpha_factor))
}

fn build_media(cfg: &GenConfig, wcfg: Option<&Value>, data: &OsdData<'_>) -> Option<Value> {
    let media = data.media.cloned().unwrap_or_default();
    let w = wcfg.unwrap_or(&Value::Null);
    let clock = w.get("clock");
    let vis = w.get("visualizer");
    let vcfg = vis.unwrap_or(&Value::Null);

    let show_clock = vb(Some(w), "show_clock", true);
    let show_cover = vb(Some(w), "show_cover", true);
    let show_title = vb(Some(w), "show_title", true);
    let show_artist = vb(Some(w), "show_artist", true);
    let show_album = vb(Some(w), "show_album", false);
    let show_progress = vb(Some(w), "show_progress", true);
    let show_status = vb(Some(w), "show_status", true);
    let show_when_no_media = vb(Some(w), "show_when_no_media", true);
    let no_media_mode = vs(Some(w), "no_media_mode", "clock");
    let has_media = media.has_media;
    if !has_media && (!show_when_no_media || no_media_mode == "hide") {
        return None;
    }
    let placeholder_title = vs(Some(w), "placeholder_title", "");
    let placeholder_artist = vs(Some(w), "placeholder_artist", "");
    let text_enabled = if has_media {
        show_title || show_artist || show_album || show_progress || show_status
    } else {
        (show_title && !placeholder_title.is_empty())
            || (show_artist && !placeholder_artist.is_empty())
    };
    let vis_enabled = vb(vis, "enabled", vb(Some(w), "show_visualizer", true));
    let vis_reserved = has_media && vis_enabled;
    let compact = if text_enabled || vis_reserved {
        false
    } else if !has_media && no_media_mode != "clock" {
        false
    } else {
        true
    };

    let width = cfg.px(vf(w, "width", 270.0)).max(60.0);
    let pad_x = cfg.px(vf(w, "padding_x", 10.0));
    let pad_y = cfg.px(vf(w, "padding_y", 8.0));
    let gap = cfg.px(vf(w, "gap", 10.0));
    let clock_d = cfg.px(vf(w, "clock_size", 48.0)).clamp(16.0, 512.0);
    let cover_radius = cfg.px(vf(w, "cover_radius", 10.0)).min(clock_d * 0.5);
    let row_gap = cfg.px(vf(w, "row_gap", 4.0));
    let title_px = cfg.px(vf(w, "title_font_size", 13.5));
    let artist_px = cfg.px(vf(w, "artist_font_size", 11.5));
    let album_px = cfg.px(vf(w, "album_font_size", 10.5));
    let progress_h = cfg.px(vf(w, "progress_height", 3.0)).clamp(1.0, 32.0);
    let status_size = cfg.px(9.0);
    let vis_w = cfg.px(vf(vcfg, "width", 48.0));
    let vis_h = cfg.px(vf(vcfg, "height", 36.0)).min(clock_d);
    let vis_bars = vi(vcfg, "bars", 12).clamp(1, 64) as usize;
    let vis_gap = cfg.px(vf(vcfg, "gap", 2.0));
    let vis_color = vis
        .and_then(|v| v.get("color"))
        .and_then(|v| v.as_str())
        .and_then(Color::parse)
        .unwrap_or(cfg.colors.pill_active);

    let (panel_w, text_w) = if compact {
        (clock_d + 2.0 * pad_x, 0.0)
    } else if !text_enabled {
        let mut ww = clock_d + 2.0 * pad_x;
        if vis_reserved {
            ww += gap + vis_w;
        }
        (ww, 0.0)
    } else {
        let ww = width.max(clock_d + 2.0 * pad_x);
        let mut tw = ww - 2.0 * pad_x - clock_d - gap;
        if vis_reserved {
            tw -= gap + vis_w;
        }
        (ww, tw.max(1.0))
    };

    let cover_action = widget_action(wcfg);
    let empty_title = if has_media {
        media.title.clone()
    } else {
        placeholder_title.clone()
    };
    let empty_artist = if has_media {
        media.artists.join(", ")
    } else {
        placeholder_artist.clone()
    };
    let empty_album = if has_media { media.album.clone() } else { String::new() };

    let mut clock_children = Vec::new();
    let mut drew_cover = false;
    if has_media && show_cover {
        if let Some(path) = media.art_path.as_deref().filter(|p| !p.is_empty()) {
            clock_children.push(json!({
                "type": "Image",
                "src": path,
                "width": clock_d,
                "height": clock_d,
                "fit": "cover",
                "radius": cover_radius,
            }));
            drew_cover = true;
        }
    }
    if drew_cover {
        let overlay = w
            .get("cover_overlay")
            .or_else(|| clock.and_then(|c| c.get("overlay")))
            .and_then(|v| v.as_str())
            .and_then(Color::parse)
            .unwrap_or_else(|| Color::new(0.0, 0.0, 0.0, 0.28));
        clock_children.push(json!({
            "type": "Rectangle",
            "width": clock_d,
            "height": clock_d,
            "radius": cover_radius,
            "background": overlay.css(),
        }));
    } else {
        let face = w
            .get("clock_face_color")
            .or_else(|| clock.and_then(|c| c.get("face_color")))
            .and_then(|v| v.as_str())
            .and_then(Color::parse)
            .unwrap_or_else(|| Color::new(1.0, 1.0, 1.0, 0.10));
        clock_children.push(json!({
            "type": "Rectangle",
            "width": clock_d,
            "height": clock_d,
            "radius": cover_radius,
            "background": face.css(),
            "border_width": cfg.px(1.0),
            "border_color": cfg.colors.border.with_alpha(cfg.colors.border.a.max(0.22)).css(),
        }));
    }
    if show_clock {
        let hand = w
            .get("clock_hand_color")
            .or_else(|| clock.and_then(|c| c.get("hand_color")))
            .and_then(|v| v.as_str())
            .and_then(Color::parse)
            .unwrap_or_else(|| Color::new(1.0, 1.0, 1.0, 0.96));
        let tick = w
            .get("clock_tick_color")
            .or_else(|| clock.and_then(|c| c.get("tick_color")))
            .and_then(|v| v.as_str())
            .and_then(Color::parse)
            .unwrap_or_else(|| Color::new(1.0, 1.0, 1.0, 0.78));
        let second = w
            .get("clock_second_color")
            .or_else(|| clock.and_then(|c| c.get("second_color")))
            .and_then(|v| v.as_str())
            .and_then(Color::parse)
            .unwrap_or(cfg.colors.pill_active);
        clock_children.push(json!({
            "type": "Clock",
            "width": clock_d,
            "height": clock_d,
            "color": hand.css(),
            "track_color": tick.css(),
            "accent_color": second.css(),
            "show_ticks": vb(clock, "show_ticks", vb(Some(w), "clock_ticks", true)),
            "show_hands": vb(clock, "show_hands", vb(Some(w), "clock_hands", true)),
            "show_second_hand": vb(clock, "show_second_hand", vb(Some(w), "clock_second_hand", true)),
        }));
    }
    let mut clock_stack = json!({
        "type": "Stack",
        "width": clock_d,
        "height": clock_d,
        "align": "center",
        "justify": "center",
        "children": clock_children,
    });
    add_action(&mut clock_stack, cover_action);

    let mut row_children = vec![clock_stack];
    if text_enabled {
        let title_color = media_text_color(w, "title_color", cfg.colors.text, 1.0);
        let artist_color = media_text_color(w, "artist_color", cfg.colors.text, 0.72);
        let album_color = media_text_color(w, "album_color", cfg.colors.text, 0.52);
        let title = if has_media { empty_title.clone() } else { placeholder_title.clone() };
        let artist = if has_media { empty_artist.clone() } else { placeholder_artist.clone() };
        let album = if has_media { empty_album.clone() } else { String::new() };
        let status_glyph = match media.status.as_str() {
            "playing" => "▶",
            "paused" => "❚❚",
            _ => "■",
        };
        let status_reserve = if has_media && show_status {
            status_size + cfg.px(3.0)
        } else {
            0.0
        };
        let mut col_children = Vec::new();
        let mut text_rows = 0usize;
        if show_title && !title.is_empty() {
            let avail = (text_w - status_reserve).max(1.0);
            if has_media && show_status {
                col_children.push(json!({
                    "type": "Row",
                    "width": text_w,
                    "spacing": cfg.px(3.0),
                    "align": "center",
                    "children": [
                        {
                            "type": "Text",
                            "text": title,
                            "font_family": cfg.font_family,
                            "font_size": title_px,
                            "font_weight": 600,
                            "color": title_color.css(),
                            "width": avail,
                            "text_align": "left",
                        },
                        {
                            "type": "Text",
                            "text": status_glyph,
                            "font_family": cfg.font_family,
                            "font_size": status_size,
                            "font_weight": 600,
                            "color": cfg.colors.text.css(),
                            "width": status_size,
                            "text_align": "center",
                        }
                    ],
                }));
            } else {
                col_children.push(json!({
                    "type": "Text",
                    "text": title,
                    "font_family": cfg.font_family,
                    "font_size": title_px,
                    "font_weight": 600,
                    "color": title_color.css(),
                    "width": text_w,
                    "text_align": "left",
                }));
            }
            text_rows += 1;
        }
        if show_artist && !artist.is_empty() {
            col_children.push(json!({
                "type": "Text",
                "text": artist,
                "font_family": cfg.font_family,
                "font_size": artist_px,
                "font_weight": 500,
                "color": artist_color.css(),
                "width": text_w,
                "text_align": "left",
            }));
            text_rows += 1;
        }
        if show_album && !album.is_empty() {
            col_children.push(json!({
                "type": "Text",
                "text": album,
                "font_family": cfg.font_family,
                "font_size": album_px,
                "font_weight": 400,
                "color": album_color.css(),
                "width": text_w,
                "text_align": "left",
            }));
            text_rows += 1;
        }
        if has_media && show_status && text_rows == 0 {
            col_children.push(json!({
                "type": "Text",
                "text": status_glyph,
                "font_family": cfg.font_family,
                "font_size": status_size,
                "font_weight": 600,
                "color": cfg.colors.text.css(),
                "width": text_w,
                "text_align": "right",
            }));
        }
        if has_media && show_progress {
            let ratio = if media.length_us > 0 {
                (media.position_us as f32 / media.length_us as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let fill = w
                .get("progress_color")
                .and_then(|v| v.as_str())
                .and_then(Color::parse)
                .unwrap_or(cfg.colors.pill_active);
            col_children.push(json!({
                "type": "Bar",
                "width": text_w,
                "height": progress_h,
                "value": ratio,
                "color": fill.css(),
                "track_color": cfg.colors.text.with_alpha(0.18).css(),
                "radius": progress_h * 0.5,
            }));
        }
        row_children.push(json!({
            "type": "Column",
            "width": text_w,
            "spacing": row_gap,
            "align": "start",
            "children": col_children,
        }));
    }
    if vis_reserved {
        let show_bars = media.status == "playing" || vb(vis, "show_when_paused", true);
        let bar_gap = vis_gap;
        let bar_w = ((vis_w - bar_gap * (vis_bars.saturating_sub(1)) as f32) / vis_bars as f32).max(1.0);
        let mut bars = Vec::new();
        if show_bars {
            for i in 0..vis_bars {
                let val = media.visualizer.get(i).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let bh = (vis_h * 0.08).max(vis_h * val);
                bars.push(json!({
                    "type": "Rectangle",
                    "width": bar_w,
                    "height": bh,
                    "background": vis_color.css(),
                    "radius": bar_w * 0.5,
                }));
            }
        }
        row_children.push(json!({
            "type": "Stack",
            "width": vis_w,
            "height": vis_h,
            "align": "center",
            "justify": "end",
            "children": [{
                "type": "Row",
                "spacing": bar_gap,
                "align": "end",
                "children": bars,
            }],
        }));
    }

    let mut panel = json!({
        "type": "Panel",
        "layout": "row",
        "width": panel_w,
        "padding_x": pad_x,
        "padding_y": pad_y,
        "background": cfg.colors.pill.css(),
        "radius": cfg.px(cfg.pill_radius),
        "border_width": cfg.px(cfg.border_width),
        "border_color": cfg.colors.pill_border.css(),
        "children": [{
            "type": "Row",
            "spacing": gap,
            "align": "center",
            "children": row_children,
        }],
    });
    let grad_cfg = w.get("cover_gradient").or_else(|| w.get("gradient"));
    let grad_enabled = vb(grad_cfg, "enabled", true);
    if has_media && grad_enabled && media.palette.len() >= 2 {
        let base = cfg.colors.background;
        let mix = vf(grad_cfg.unwrap_or(&Value::Null), "mix", 0.42).clamp(0.0, 1.0);
        let angle = vf(grad_cfg.unwrap_or(&Value::Null), "angle", 135.0);
        let opacity = vf(grad_cfg.unwrap_or(&Value::Null), "opacity", 0.92).clamp(0.0, 1.0);
        let blend = |c: Color| {
            Color::new(
                c.r * (1.0 - mix) + base.r * mix,
                c.g * (1.0 - mix) + base.g * mix,
                c.b * (1.0 - mix) + base.b * mix,
                1.0,
            )
        };
        if let (Some(c0), Some(c1)) = (
            Color::parse(&media.palette[0]).map(blend),
            Color::parse(&media.palette[1]).map(blend),
        ) {
            panel.as_object_mut().unwrap().insert(
                "background_gradient".into(),
                json!({
                    "angle": angle,
                    "start": c0.css(),
                    "end": c1.css(),
                    "opacity": opacity,
                }),
            );
        }
    }
    Some(panel)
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

fn vb(v: Option<&Value>, key: &str, def: bool) -> bool {
    match v.and_then(|v| v.get(key)) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => matches!(s.as_str(), "true" | "1" | "yes" | "on"),
        _ => def,
    }
}

fn vs(v: Option<&Value>, key: &str, def: &str) -> String {
    v.and_then(|v| v.get(key))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| def.to_string())
}
