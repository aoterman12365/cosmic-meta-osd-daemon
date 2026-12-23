use meta_shell_common::color::Color;
use meta_shell_common::state::{WindowInfo, WorkspaceInfo};
use serde_json::{json, Value};
use std::collections::HashMap;

pub fn build(
    frontend_cfg: &Value,
    workspaces: &[WorkspaceInfo],
    icons_json: &str,
    now_ms: i64,
) -> Value {
    let ui_scale = vf(frontend_cfg, "ui_scale", 1.0);
    let font_family = frontend_cfg
        .get("font_family")
        .and_then(|v| v.as_str())
        .unwrap_or("Sans")
        .to_string();
    let colors = frontend_cfg.get("colors").cloned().unwrap_or(Value::Null);
    let wcfg = frontend_cfg
        .get("widgets")
        .and_then(|w| w.get("workspaces"))
        .cloned()
        .unwrap_or(Value::Null);
    let px = |v: f32| v * ui_scale;
    let icon_scale = vf(&wcfg, "icon_scale", 1.6).clamp(0.5, 4.0);
    let number_gap = px(vf(&wcfg, "number_gap", 2.0)).clamp(0.0, 64.0);
    let show_divider = vb(&wcfg, "show_divider", true);
    let divider_width = px(vf(&wcfg, "divider_width", 0.5)).clamp(0.0, 16.0);
    let divider_alpha = vf(&wcfg, "divider_alpha", 0.24).clamp(0.0, 1.0);
    let divider_custom = opt_color(&wcfg, "divider_color");
    let focus_bg = opt_color(&wcfg, "focus_bg_color")
        .or_else(|| opt_color(&wcfg, "focused_bg_color"))
        .or_else(|| opt_color(&wcfg, "focus_bg"))
        .unwrap_or(Color::new(0xa1 as f32 / 255.0, 0xc0 as f32 / 255.0, 0xeb as f32 / 255.0, 0.24));
    let focus_border = opt_color(&wcfg, "focus_border_color")
        .or_else(|| opt_color(&wcfg, "focused_border_color"))
        .or_else(|| opt_color(&wcfg, "focus_border"))
        .unwrap_or(Color::new(0xa1 as f32 / 255.0, 0xc0 as f32 / 255.0, 0xeb as f32 / 255.0, 1.0));
    let label_mode = vs(Some(&wcfg), "label_mode", "name").to_ascii_lowercase();
    let label_sep = vs(Some(&wcfg), "label_separator", " ");
    let empty_cfg = wcfg.get("empty_workspace");
    let empty_enabled = vb_opt(empty_cfg, "enabled", true);
    let icon_l = px(vf(frontend_cfg, "icon_size", 22.0)) * icon_scale;
    let num_px = px(vf(frontend_cfg, "number_font_size", 15.0));
    let more_px = px(vf(frontend_cfg, "more_font_size", 11.0));
    let pad_x = px(vf(frontend_cfg, "pill_padding_x", 10.0));
    let pad_y = px(vf(frontend_cfg, "pill_padding_y", 5.0));
    let item_gap = px(vf(frontend_cfg, "item_gap", 5.0));
    let pill_gap = px(vf(frontend_cfg, "pill_gap", 6.0));
    let pill_r = px(vf(frontend_cfg, "pill_radius", 13.0));
    let border_w = px(vf(frontend_cfg, "border_width", 1.0));
    let minimized_opacity = vf(frontend_cfg, "minimized_opacity", 0.45).clamp(0.0, 1.0);
    let text_color = cfg_color(&colors, "text", Color::new(1.0, 1.0, 1.0, 0.92));
    let pill = cfg_color(&colors, "pill", Color::new(1.0, 1.0, 1.0, 0.08));
    let pill_border = cfg_color(&colors, "pill_border", Color::new(1.0, 1.0, 1.0, 0.04));
    let urgent = cfg_color(&colors, "urgent", Color::new(0xe0 as f32 / 255.0, 0x6c as f32 / 255.0, 0x75 as f32 / 255.0, 1.0));
    let max_icons = backend_cfg_icon_cap(frontend_cfg);

    let icons = parse_icons(icons_json);
    let mut ordered: Vec<(usize, &WorkspaceInfo)> = workspaces
        .iter()
        .enumerate()
        .filter(|(_, ws)| !ws.hidden)
        .collect();
    ordered.sort_by_key(|(i, ws)| (if ws.index > 0 { ws.index } else { *i as i64 + 1 }, *i));

    let mut items = Vec::new();
    for (i, ws) in &ordered {
        let ws_active = ws.active;
        let index = if ws.index > 0 { ws.index } else { *i as i64 + 1 };
        let idx = index.to_string();
        let name = ws.name.trim();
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
        let mut windows: Vec<&WindowInfo> = ws.windows.iter().collect();
        let total = windows.len();
        if total > max_icons {
            if let Some(pos) = windows
                .iter()
                .position(|w| ws_active && w.activated)
            {
                if pos >= max_icons {
                    let last = max_icons.saturating_sub(1);
                    windows.swap(pos, last);
                }
            }
            windows.truncate(max_icons);
        }
        let overflow = total.saturating_sub(windows.len());
        let mut win_values = Vec::new();
        for win in windows {
            let app = if win.app_id.is_empty() {
                "unknown"
            } else {
                win.app_id.as_str()
            };
            let icon = icons.get(app).cloned();
            let focused = ws_active && win.activated;
            let fallback_bg = text_color
                .with_alpha(if win.minimized { 0.12 } else { 0.22 })
                .css();
            win_values.push(json!({
                "id": win.id,
                "app_id": app,
                "icon": icon,
                "has_icon": icon.is_some(),
                "no_icon": icon.is_none(),
                "opacity": if win.minimized { minimized_opacity } else { 1.0 },
                "bg": if focused { focus_bg.css() } else { "rgba(0, 0, 0, 0)".to_string() },
                "border_width": if focused { px(1.2).max(1.0) } else { 0.0 },
                "border_color": focus_border.css(),
                "fallback_bg": fallback_bg,
            }));
        }
        let empty = windows_is_empty(&win_values) && overflow == 0;
        let empty = empty && empty_enabled;
        let has_content = !windows_is_empty(&win_values) || overflow > 0;
        let divider_color = divider_custom.unwrap_or_else(|| {
            text_color.with_alpha(divider_alpha * text_color.a)
        });
        let mut divider_color = divider_color;
        if divider_custom.is_some() {
            divider_color.a *= divider_alpha;
        }
        let placeholder_w = (icon_l * 0.5).max(3.0);
        let empty_bg = empty_cfg
            .and_then(|v| v.get("bg_color"))
            .and_then(|v| v.as_str())
            .and_then(Color::parse)
            .unwrap_or_else(|| text_color.with_alpha(0.05));
        let empty_border = empty_cfg
            .and_then(|v| v.get("border_color"))
            .and_then(|v| v.as_str())
            .and_then(Color::parse)
            .unwrap_or_else(|| text_color.with_alpha(0.30));
        items.push(json!({
            "id": ws.id,
            "name": ws.name,
            "label": label,
            "empty": empty,
            "has_content": has_content,
            "has_overflow": overflow > 0,
            "overflow_text": format!("+{overflow}"),
            "placeholder_w": placeholder_w,
            "placeholder_radius": placeholder_w * 0.5,
            "empty_bg": empty_bg.css(),
            "empty_border": empty_border.css(),
            "empty_border_width": px(1.1).max(1.0),
            "pill_bg": pill.css(),
            "border_width": border_w,
            "border_color": if ws.urgent { urgent.css() } else { pill_border.css() },
            "divider_color": divider_color.css(),
            "windows": win_values,
        }));
    }

    let bar_label = workspaces
        .iter()
        .find(|w| w.active && !w.hidden)
        .map(|w| if w.index > 0 { w.index.to_string() } else { "1".to_string() })
        .unwrap_or_default();

    json!({
        "version": 1,
        "updated_ms": now_ms,
        "osd": {
            "visible": !items.is_empty(),
            "font_family": font_family,
            "num_px": num_px,
            "more_px": more_px,
            "icon_l": icon_l,
            "item_gap": item_gap,
            "pill_gap": pill_gap,
            "pill_pad_x": pad_x,
            "pill_pad_y": pad_y,
            "num_gap": number_gap,
            "pill_radius": pill_r,
            "border_width": border_w,
            "text_color": text_color.css(),
            "show_divider": show_divider,
            "divider_width": divider_width.max(0.5),
            "divider_radius": divider_width.max(0.5) * 0.5,
            "focus_radius": px(8.0),
            "fallback_radius": px(5.0),
            "minimized_opacity": minimized_opacity,
            "items": items,
        },
        "bar": { "label": bar_label },
    })
}

fn windows_is_empty(v: &[Value]) -> bool {
    v.is_empty()
}

fn backend_cfg_icon_cap(frontend_cfg: &Value) -> usize {
    vf(frontend_cfg, "max_icons", 5.0).max(0.0) as usize
}

fn parse_icons(text: &str) -> HashMap<String, String> {
    let root: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let mut out = HashMap::new();
    if let Some(obj) = root.get("icons").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            if let Some(s) = v.as_str() {
                out.insert(k.clone(), s.to_string());
            }
        }
    }
    out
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

fn vf(v: &Value, key: &str, def: f32) -> f32 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_f64().map(|x| x as f32).unwrap_or(def),
        Some(Value::String(s)) => s.parse::<f32>().unwrap_or(def),
        _ => def,
    }
}

fn vb(v: &Value, key: &str, def: bool) -> bool {
    vb_opt(Some(v), key, def)
}

fn vb_opt(v: Option<&Value>, key: &str, def: bool) -> bool {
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
