use crate::bar::BarItem;
use serde_json::{json, Map, Value};

pub fn build_file(items: &[BarItem], seq: i64, now_ms: i64) -> (String, String) {
    let mut islands = Map::new();
    for side in ["left", "center", "right"] {
        let list: Vec<&BarItem> = items
            .iter()
            .filter(|it| it.island.as_deref() == Some(side))
            .collect();
        if list.is_empty() {
            islands.insert(side.to_string(), Value::Null);
        } else {
            islands.insert(side.to_string(), build_island(side, &list));
        }
    }
    let key = serde_json::to_string(&islands).unwrap_or_default();
    let file = json!({
        "version": 1,
        "seq": seq,
        "updated_ms": now_ms,
        "islands": Value::Object(islands),
    });
    let text = serde_json::to_string(&file).unwrap_or_else(|_| "{}".into());
    (key, text)
}

fn build_island(side: &str, items: &[&BarItem]) -> Value {
    let mut children = Vec::with_capacity(items.len());
    for it in items {
        if it.id == "flags" {
            let mut node = json!({
                "type": "Dots",
                "style": "bar.flags",
                "rows": 3,
                "columns": 1,
                "mask": it.mask.unwrap_or(0),
            });
            if let Some(color) = it.color.as_deref() {
                node.as_object_mut()
                    .unwrap()
                    .insert("color".into(), Value::String(color.to_string()));
            }
            if let Some(font_size) = it.font_size {
                // Keep the old Braille-line box height so the island height does
                // not change when flags move from glyphs to vector dots.
                node.as_object_mut()
                    .unwrap()
                    .insert("height".into(), json!(font_size * 1.3));
            }
            children.push(node);
            continue;
        }
        let mut node = json!({
            "type": "Text",
            "style": "bar.item",
            "text": it.text,
            "slots": it.slots.unwrap_or(0),
            "text_align": it.align.clone().unwrap_or_else(|| "center".into()),
            "visible": it.visible,
        });
        let obj = node.as_object_mut().unwrap();
        if let Some(font) = it.font.as_deref() {
            obj.insert("font_family".into(), Value::String(font.to_string()));
        }
        if let Some(size) = it.font_size {
            obj.insert("font_size".into(), json!(size));
        }
        if let Some(weight) = it.weight {
            obj.insert("font_weight".into(), json!(weight));
        }
        if let Some(color) = it.color.as_deref() {
            obj.insert("color".into(), Value::String(color.to_string()));
        }
        if let Some(valign) = it.valign.as_deref() {
            obj.insert("text_valign".into(), Value::String(valign.to_string()));
        }
        if it.anchor_center {
            obj.insert("anchor_center".into(), Value::Bool(true));
        }
        children.push(node);
    }

    let mut row = json!({
        "type": "Row",
        "style": "bar.row",
        "children": children,
    });
    if side == "center" {
        row.as_object_mut()
            .unwrap()
            .insert("center_symmetric".into(), Value::Bool(true));
    }
    let skin = if side == "center" {
        "island.center"
    } else {
        "island.side"
    };
    json!({
        "version": 1,
        "root": {
            "type": "Panel",
            "skin": skin,
            "children": [row],
        }
    })
}
