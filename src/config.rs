use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct BackendConfig {
    pub icon_px: u32,
    pub icon_theme: String,
    pub fallback_themes: Vec<String>,
    pub scratchpad_name: String,
    pub system_poll_ms: u64,
    pub workspace_slots: Vec<String>,
    pub workspace_count: u32,
    pub bar_content: serde_json::Value,
    pub top_bars: serde_json::Value,
}

impl Default for BackendConfig {
    fn default() -> Self {
        Self {
            icon_px: 64,
            icon_theme: String::new(),
            fallback_themes: vec![
                "hicolor".into(),
                "Adwaita".into(),
                "Cosmic".into(),
                "Papirus".into(),
                "breeze".into(),
                "breeze-dark".into(),
            ],
            scratchpad_name: "scratch".into(),
            system_poll_ms: 2000,
            workspace_slots: Vec::new(),
            workspace_count: 0,
            bar_content: serde_json::Value::Null,
            top_bars: serde_json::Value::Null,
        }
    }
}

#[derive(Deserialize, Default)]
struct RawConfig {
    icon_px: Option<i64>,
    icon_theme: Option<String>,
    fallback_themes: Option<Vec<String>>,
    scratchpad_name: Option<String>,
    system_poll_ms: Option<i64>,
    workspace_slots: Option<Vec<serde_json::Value>>,
    workspace_count: Option<i64>,
    bar_content: Option<serde_json::Value>,
    top_bars: Option<serde_json::Value>,
}

pub fn config_path() -> PathBuf {
    if let Ok(p) = std::env::var("META_SHELL_BACKEND_CONFIG") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("meta-shell/backend.json");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config/meta-shell/backend.json");
    }
    PathBuf::from("/tmp/meta-shell/backend.json")
}

pub fn load_config(path: &PathBuf) -> BackendConfig {
    let mut cfg = BackendConfig::default();
    let Ok(text) = fs::read_to_string(path) else {
        return cfg;
    };
    let Ok(raw) = serde_json::from_str::<RawConfig>(&text) else {
        return cfg;
    };
    if let Some(px) = raw.icon_px {
        cfg.icon_px = px.clamp(16, 512) as u32;
    }
    if let Some(theme) = raw.icon_theme {
        cfg.icon_theme = theme;
    }
    if let Some(fb) = raw.fallback_themes {
        let list: Vec<String> = fb.into_iter().filter(|s| !s.is_empty()).collect();
        if !list.is_empty() {
            cfg.fallback_themes = list;
        }
    }
    if let Some(name) = raw.scratchpad_name {
        let name = name.trim();
        if !name.is_empty() {
            cfg.scratchpad_name = name.chars().take(64).collect();
        }
    }
    if let Some(ms) = raw.system_poll_ms {
        cfg.system_poll_ms = ms.clamp(500, 60_000) as u64;
    }
    if let Some(slots) = raw.workspace_slots {
        let mut list = Vec::new();
        for v in slots {
            let s = match v {
                serde_json::Value::String(s) => s.trim().to_string(),
                serde_json::Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            if s.is_empty() {
                continue;
            }
            let s: String = s.chars().take(64).collect();
            if !list.contains(&s) {
                list.push(s);
            }
            if list.len() >= 64 {
                break;
            }
        }
        cfg.workspace_slots = list;
    }
    if let Some(count) = raw.workspace_count {
        cfg.workspace_count = count.clamp(0, 64) as u32;
    }
    if let Some(bc) = raw.bar_content {
        if bc.is_object() {
            cfg.bar_content = bc;
        }
    }
    if let Some(tb) = raw.top_bars {
        if tb.is_object() {
            cfg.top_bars = tb;
        }
    }
    cfg
}

impl BackendConfig {
    pub fn effective_workspace_slots(&self) -> Vec<String> {
        if !self.workspace_slots.is_empty() {
            return self.workspace_slots.clone();
        }
        if self.workspace_count > 0 {
            return (1..=self.workspace_count).map(|i| i.to_string()).collect();
        }
        Vec::new()
    }
}
