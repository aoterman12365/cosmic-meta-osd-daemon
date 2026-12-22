use crate::config::load_config;
use crate::icons::IconResolver;
use crate::{log, write_atomic};
use serde::Serialize;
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

#[derive(Clone, Debug, Default, Serialize)]
struct TrayFile {
    version: u32,
    updated_ms: i64,
    items: Vec<TrayItemOut>,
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

    fn render_items(&mut self, items: &[(String, StatusNotifierItem)], now_ms: i64) -> (String, String) {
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
        let items_key = serde_json::to_string(&out).unwrap_or_else(|_| "[]".into());
        let file = TrayFile {
            version: 1,
            updated_ms: now_ms,
            items: out,
        };
        let json = serde_json::to_string(&file).unwrap_or_else(|_| "{}".into());
        (items_key, json)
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

fn empty_file() -> String {
    serde_json::to_string(&TrayFile {
        version: 1,
        updated_ms: crate::now_ms(),
        items: Vec::new(),
    })
    .unwrap_or_else(|_| "{}".into())
}

pub fn start(runtime_dir: PathBuf, config_path: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("tray-sni".into())
        .spawn(move || {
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
                let tray_path = runtime_dir.join("tray.json");
                let client = match system_tray::client::Client::new().await {
                    Ok(c) => c,
                    Err(e) => {
                        log(&format!("tray SNI init failed: {e}"));
                        let _ = fs::set_permissions(&runtime_dir, fs::Permissions::from_mode(0o700));
                        let _ = write_atomic(&tray_path, &empty_file());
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
                    let (key, json) = renderer.render_items(&snapshot, crate::now_ms());
                    if key != last_key {
                        if let Err(e) = write_atomic(&tray_path, &json) {
                            log(&format!("write tray.json failed: {e}"));
                        } else {
                            last_key = key;
                        }
                    }
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn best_pixmap_picks_largest_valid() {
        let small = IconPixmap { width: 16, height: 16, pixels: vec![0; 16 * 16 * 4] };
        let big = IconPixmap { width: 32, height: 32, pixels: vec![0; 32 * 32 * 4] };
        let bad = IconPixmap { width: 64, height: 64, pixels: vec![0; 4] };
        let list = vec![small.clone(), big.clone(), bad];
        let picked = best_pixmap(&list).unwrap();
        assert_eq!(picked.width, 32);
    }
}
