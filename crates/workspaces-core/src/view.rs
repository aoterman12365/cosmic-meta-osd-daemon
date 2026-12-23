use meta_shell_common::state::WorkspaceInfo;
use serde_json::{json, Value};
use std::collections::HashMap;

pub fn build(
    workspaces: &[WorkspaceInfo],
    icons_json: &str,
    now_ms: i64,
) -> Value {
    let icons = parse_icons(icons_json);
    let mut ordered: Vec<(usize, &WorkspaceInfo)> = workspaces
        .iter()
        .enumerate()
        .filter(|(_, ws)| !ws.hidden)
        .collect();
    ordered.sort_by_key(|(i, ws)| (if ws.index > 0 { ws.index } else { *i as i64 + 1 }, *i));

    let mut items = Vec::new();
    for (i, ws) in &ordered {
        let index = if ws.index > 0 { ws.index } else { *i as i64 + 1 };
        let idx = index.to_string();
        let name = ws.name.trim();
        let label = if name.is_empty() { idx.clone() } else { name.to_string() };
        let windows: Vec<Value> = ws
            .windows
            .iter()
            .map(|win| {
                let app = if win.app_id.is_empty() {
                    "unknown"
                } else {
                    win.app_id.as_str()
                };
                let icon = icons.get(app).cloned();
                json!({
                    "id": win.id,
                    "app_id": app,
                    "icon": icon,
                    "minimized": win.minimized,
                    "focused": ws.active && win.activated,
                })
            })
            .collect();
        items.push(json!({
            "id": ws.id,
            "index": index,
            "name": ws.name,
            "label": label,
            "active": ws.active,
            "urgent": ws.urgent,
            "windows": windows,
        }));
    }

    let bar_label = ordered
        .iter()
        .find(|(_, w)| w.active)
        .map(|(_, w)| if w.index > 0 { w.index.to_string() } else { "1".to_string() })
        .unwrap_or_default();

    json!({
        "version": 1,
        "updated_ms": now_ms,
        "items": items,
        "bar": { "label": bar_label },
    })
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
