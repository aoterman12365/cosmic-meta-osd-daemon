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
}

pub fn config_path() -> PathBuf {
    if let Ok(p) = std::env::var("COSMIC_META_OSD_BACKEND_CONFIG") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("cosmic-meta-osd/backend.json");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config/cosmic-meta-osd/backend.json");
    }
    PathBuf::from("/tmp/cosmic-meta-osd/backend.json")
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
    cfg
}
