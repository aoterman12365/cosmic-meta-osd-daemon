use crate::config::BackendConfig;
use crate::state::Snapshot;
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
struct IconEntry {
    png_path: Option<String>,
    last_attempt_ms: u64,
}

pub struct IconResolver {
    runtime_dir: PathBuf,
    icons_dir: PathBuf,
    config: BackendConfig,
    desktop_map: Option<HashMap<String, String>>,
    entries: HashMap<String, IconEntry>,
}

impl IconResolver {
    pub fn new(runtime_dir: &Path, config: BackendConfig) -> Self {
        let icons_dir = runtime_dir.join("icons");
        let _ = fs::create_dir_all(&icons_dir);
        let _ = set_dir_mode(runtime_dir);
        let _ = set_dir_mode(&icons_dir);
        Self {
            runtime_dir: runtime_dir.to_path_buf(),
            icons_dir,
            config,
            desktop_map: None,
            entries: HashMap::new(),
        }
    }

    pub fn runtime_dir(&self) -> &Path {
        &self.runtime_dir
    }

    pub fn config(&self) -> &BackendConfig {
        &self.config
    }

    pub fn configure(&mut self, new_cfg: BackendConfig) -> bool {
        if self.config.icon_px == new_cfg.icon_px
            && self.config.icon_theme == new_cfg.icon_theme
            && self.config.fallback_themes == new_cfg.fallback_themes
            && self.config.scratchpad_name == new_cfg.scratchpad_name
            && self.config.system_poll_ms == new_cfg.system_poll_ms
            && self.config.workspace_slots == new_cfg.workspace_slots
            && self.config.workspace_count == new_cfg.workspace_count
        {
            return false;
        }
        let icon_changed = self.config.icon_px != new_cfg.icon_px
            || self.config.icon_theme != new_cfg.icon_theme
            || self.config.fallback_themes != new_cfg.fallback_themes;
        self.config = new_cfg;
        if icon_changed {
            for (_, entry) in self.entries.iter_mut() {
                if let Some(p) = entry.png_path.take() {
                    let _ = fs::remove_file(p);
                }
                entry.last_attempt_ms = 0;
            }
        }
        true
    }

    pub fn ensure_for_snapshot(&mut self, snap: &Snapshot, now_ms: u64) {
        let mut app_ids: Vec<String> = Vec::new();
        for ws in &snap.workspaces {
            for w in &ws.windows {
                app_ids.push(w.app_id.clone());
            }
        }
        for w in &snap.scratchpad {
            app_ids.push(w.app_id.clone());
        }
        app_ids.sort();
        app_ids.dedup();
        for app_id in app_ids {
            if app_id.is_empty() {
                continue;
            }
            self.ensure_entry(&app_id, now_ms);
        }
    }

    fn ensure_entry(&mut self, app_id: &str, now_ms: u64) {
        if let Some(entry) = self.entries.get(app_id) {
            if entry.png_path.is_some() {
                return;
            }
        }
        let last_attempt = self.entries.get(app_id).map(|e| e.last_attempt_ms).unwrap_or(0);
        if last_attempt != 0 && now_ms.saturating_sub(last_attempt) < 10_000 {
            return;
        }
        let resolved = self.resolve_and_render(app_id, now_ms);
        self.entries.insert(
            app_id.to_string(),
            IconEntry {
                png_path: resolved,
                last_attempt_ms: now_ms,
            },
        );
    }

    fn resolve_and_render(&mut self, app_id: &str, _now_ms: u64) -> Option<String> {
        let icon_name = resolve_icon_name(self.desktop_map_mut(), app_id);
        let mut candidates: Vec<String> = Vec::new();
        candidates.push(icon_name.clone());
        candidates.push(app_id.to_string());
        candidates.push("application-x-executable".to_string());
        candidates.dedup();
        let mut used_path: Option<PathBuf> = None;
        for cand in candidates {
            if cand.is_empty() {
                continue;
            }
            if let Some(path) = self.find_icon_file(&cand) {
                used_path = Some(path);
                break;
            }
        }
        let path = used_path?;
        let key = format!("{}|{}|{}", app_id, path.display(), self.config.icon_px);
        let hash = fnv1a(key.as_bytes());
        let out = self.icons_dir.join(format!("icon-{:016x}.png", hash));
        if render_icon_to_png(&path, self.config.icon_px, &out).is_err() {
            return None;
        }
        let _ = fs::set_permissions(&out, fs::Permissions::from_mode(0o600));
        Some(out.to_string_lossy().into_owned())
    }

    fn desktop_map_mut(&mut self) -> &mut HashMap<String, String> {
        if self.desktop_map.is_none() {
            self.desktop_map = Some(load_desktop_map());
        }
        self.desktop_map.as_mut().unwrap()
    }

    fn theme_name(&self) -> String {
        if !self.config.icon_theme.is_empty() {
            return self.config.icon_theme.clone();
        }
        if let Ok(t) = std::env::var("GTK_ICON_THEME") {
            if !t.is_empty() {
                return t;
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let cfg = PathBuf::from(home).join(".config/gtk-3.0/settings.ini");
            if let Ok(text) = fs::read_to_string(cfg) {
                for line in text.lines() {
                    let line = line.trim();
                    if let Some(v) = line.strip_prefix("gtk-icon-theme-name=") {
                        let v = v.trim();
                        if !v.is_empty() {
                            return v.to_string();
                        }
                    }
                }
            }
        }
        "Papirus-Dark".to_string()
    }

    fn find_icon_file(&self, icon: &str) -> Option<PathBuf> {
        if icon.starts_with('/') {
            let p = PathBuf::from(icon);
            return p.is_file().then_some(p);
        }
        let theme = self.theme_name();
        let mut themes: Vec<String> = vec![theme];
        for fb in &self.config.fallback_themes {
            if !themes.iter().any(|t| t.eq_ignore_ascii_case(fb)) {
                themes.push(fb.clone());
            }
        }
        let roots = icon_roots();
        const SIZES: &[&str] = &[
            "64x64/apps", "64x64/status",
            "64x64@2x/apps", "48x48/apps", "48x48@2x/apps", "48x48/status",
            "32x32@2x/apps", "96x96/apps", "128x128/apps", "256x256/apps",
            "scalable/apps", "scalable/status",
            "32x32/apps", "32x32/status",
            "24x24/apps", "24x24/status",
            "22x22/apps", "22x22/status",
            "16x16/apps", "16x16/status",
            "apps/scalable", "apps/48", "apps/64", "apps/128",
        ];
        for t in &themes {
            for root in &roots {
                for size in SIZES {
                    for ext in ["svg", "png"] {
                        let p = root.join(t).join(size).join(format!("{}.{}", icon, ext));
                        if p.is_file() {
                            return Some(p);
                        }
                    }
                }
            }
        }
        // Symbolic icons often live under paths such as
        // `<theme>/32x32/symbolic/devices/foo-symbolic.svg` (Papirus)
        // or `<theme>/devices/22/foo-symbolic.svg` (Breeze).
        for t in &themes {
            for root in &roots {
                if let Some(p) = find_file_recursive(&root.join(t), icon, 5) {
                    return Some(p);
                }
            }
        }
        // Try the non-symbolic variant if only a symbolic name was supplied.
        if let Some(base) = icon.strip_suffix("-symbolic") {
            if !base.is_empty() && base != icon {
                return self.find_icon_file(base);
            }
        }
        None
    }

    pub fn render_named_icon(
        &self,
        icon_name: &str,
        extra_theme_path: Option<&str>,
        px: u32,
        dst: &Path,
        tint: Option<[u8; 3]>,
    ) -> Result<(), String> {
        if let Some(extra) = extra_theme_path.filter(|p| !p.is_empty()) {
            let extra = Path::new(extra);
            for base in [extra.to_path_buf(), extra.join("hicolor"), extra.join("apps"), extra.join("status")] {
                for ext in ["png", "svg"] {
                    let p = base.join(format!("{icon_name}.{ext}"));
                    if p.is_file() {
                        return render_icon_to_png_tinted(&p, px, dst, tint);
                    }
                }
            }
            if let Some(found) = find_file_recursive(extra, icon_name, 4) {
                return render_icon_to_png_tinted(&found, px, dst, tint);
            }
        }
        let path = self.find_icon_file(icon_name).ok_or_else(|| format!("icon not found: {icon_name}"))?;
        render_icon_to_png_tinted(&path, px, dst, tint)
    }

    pub fn json(&self) -> String {
        let mut map = serde_json::Map::new();
        let mut keys: Vec<&String> = self.entries.keys().collect();
        keys.sort();
        for k in keys {
            if let Some(p) = &self.entries[k].png_path {
                map.insert(k.clone(), serde_json::Value::String(p.clone()));
            }
        }
        let value = serde_json::json!({
            "version": 1,
            "icon_px": self.config.icon_px,
            "theme": self.theme_name(),
            "icons": serde_json::Value::Object(map),
        });
        serde_json::to_string(&value).unwrap_or_else(|_| "{}".into())
    }
}

fn set_dir_mode(path: &Path) -> std::io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

fn icon_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if !roots.iter().any(|r| r == &p) {
            roots.push(p);
        }
    };
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.is_empty() {
            push_unique(PathBuf::from(xdg).join("icons"));
        }
    } else if let Ok(home) = std::env::var("HOME") {
        push_unique(PathBuf::from(home).join(".local/share/icons"));
    }
    if let Ok(home) = std::env::var("HOME") {
        push_unique(PathBuf::from(&home).join(".icons"));
        push_unique(PathBuf::from(&home).join(".nix-profile/share/icons"));
    }
    if let Ok(dirs) = std::env::var("XDG_DATA_DIRS") {
        for d in dirs.split(':') {
            if !d.is_empty() {
                push_unique(PathBuf::from(d).join("icons"));
            }
        }
    }
    push_unique(PathBuf::from("/run/current-system/sw/share/icons"));
    push_unique(PathBuf::from("/usr/share/icons"));
    push_unique(PathBuf::from("/usr/local/share/icons"));
    roots
}

fn data_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if !dirs.iter().any(|r| r == &p) {
            dirs.push(p);
        }
    };
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.is_empty() {
            push_unique(PathBuf::from(xdg));
        }
    } else if let Ok(home) = std::env::var("HOME") {
        push_unique(PathBuf::from(home).join(".local/share"));
    }
    if let Ok(home) = std::env::var("HOME") {
        push_unique(PathBuf::from(home).join(".nix-profile/share"));
    }
    if let Ok(xdg_dirs) = std::env::var("XDG_DATA_DIRS") {
        for d in xdg_dirs.split(':') {
            if !d.is_empty() {
                push_unique(PathBuf::from(d));
            }
        }
    }
    push_unique(PathBuf::from("/run/current-system/sw/share"));
    push_unique(PathBuf::from("/usr/local/share"));
    push_unique(PathBuf::from("/usr/share"));
    dirs
}

fn load_desktop_map() -> HashMap<String, String> {
    let mut map: HashMap<String, String> = HashMap::new();
    for data_dir in data_dirs() {
        let app_dir = data_dir.join("applications");
        let Ok(rd) = fs::read_dir(&app_dir) else {
            continue;
        };
        for ent in rd.flatten() {
            let path = ent.path();
            if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                continue;
            }
            parse_desktop_file(&path, &mut map);
        }
    }
    map
}

fn parse_desktop_file(path: &Path, map: &mut HashMap<String, String>) {
    let Ok(mut f) = fs::File::open(path) else {
        return;
    };
    let mut text = String::new();
    if f.read_to_string(&mut text).is_err() {
        return;
    }
    let mut icon = String::new();
    let mut wmclass = String::new();
    let mut exec = String::new();
    let mut name = String::new();
    let mut in_entry = false;
    for raw in text.lines() {
        let s = raw.trim();
        if s.starts_with('[') && s.ends_with(']') {
            in_entry = s == "[Desktop Entry]";
            continue;
        }
        if !in_entry || s.is_empty() || s.starts_with('#') {
            continue;
        }
        let Some((k, v)) = s.split_once('=') else {
            continue;
        };
        match k {
            "Icon" => icon = v.trim().to_string(),
            "StartupWMClass" => wmclass = v.trim().to_string(),
            "Exec" => exec = v.trim().to_string(),
            "Name" => name = v.trim().to_string(),
            _ => {}
        }
    }
    if icon.is_empty() {
        return;
    }
    let mut add = |key: &str| {
        if key.is_empty() {
            return;
        }
        map.entry(key.to_ascii_lowercase())
            .or_insert_with(|| icon.clone());
    };
    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
        add(stem);
    }
    add(&wmclass);
    add(&name);
    if !exec.is_empty() {
        let first = exec
            .trim_start_matches([' ', '"', '\''])
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches(['"', '\'']);
        if !first.is_empty() {
            if let Some(base) = Path::new(first).file_name().and_then(|s| s.to_str()) {
                add(base);
            }
            add(first);
        }
    }
}

fn resolve_icon_name(map: &mut HashMap<String, String>, app_id: &str) -> String {
    if app_id.is_empty() {
        return "application-x-executable".into();
    }
    let key = app_id.to_ascii_lowercase();
    if let Some(v) = map.get(&key) {
        return v.clone();
    }
    let mut base = key.as_str();
    if let Some(stripped) = base.strip_suffix(".desktop") {
        base = stripped;
        if let Some(v) = map.get(base) {
            return v.clone();
        }
    }
    for suffix in ["-browser", "-bin", "-client"] {
        if let Some(stripped) = base.strip_suffix(suffix) {
            if let Some(v) = map.get(stripped) {
                return v.clone();
            }
        }
    }
    app_id.to_string()
}

fn find_file_recursive(root: &Path, icon_name: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 { return None; }
    let entries = fs::read_dir(root).ok()?;
    let mut dirs = Vec::new();
    for ent in entries.flatten() {
        let path = ent.path();
        if path.is_dir() {
            dirs.push(path);
        } else if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if name == format!("{icon_name}.png") || name == format!("{icon_name}.svg") {
                return Some(path);
            }
        }
    }
    dirs.sort();
    for d in dirs {
        if let Some(found) = find_file_recursive(&d, icon_name, depth - 1) {
            return Some(found);
        }
    }
    None
}

fn fnv1a(data: &[u8]) -> u64 {
    let mut h: u64 = 1469598103934665603;
    for b in data {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h
}

pub(crate) fn render_icon_to_png(src: &Path, px: u32, dst: &Path) -> Result<(), String> {
    render_icon_to_png_tinted(src, px, dst, None)
}

pub(crate) fn render_icon_to_png_tinted(
    src: &Path,
    px: u32,
    dst: &Path,
    tint: Option<[u8; 3]>,
) -> Result<(), String> {
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut pixmap = if ext == "svg" {
        let data = fs::read(src).map_err(|e| e.to_string())?;
        let opt = resvg::usvg::Options::default();
        let resolvers = resvg::usvg::Resolvers::default();
        let tree = resvg::usvg::Tree::from_data(&data, &opt, &resolvers).map_err(|e| e.to_string())?;
        let sz = tree.size();
        let scale = (px as f32 / sz.width()).min(px as f32 / sz.height());
        let mut pixmap = tiny_skia::Pixmap::new(px, px).ok_or("pixmap alloc failed")?;
        let w = sz.width() * scale;
        let h = sz.height() * scale;
        let tx = (px as f32 - w) / 2.0;
        let ty = (px as f32 - h) / 2.0;
        let transform = tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, tx, ty);
        resvg::render(&tree, transform, &mut pixmap.as_mut());
        pixmap
    } else {
        let img = image::open(src).map_err(|e| e.to_string())?;
        let resized = img.resize_exact(px, px, image::imageops::FilterType::Lanczos3);
        crate::icons::rgba_to_pixmap(&resized.to_rgba8()).ok_or("pixmap alloc failed")?
    };
    if let Some(rgb) = tint {
        let data = pixmap.data_mut();
        for px in data.chunks_exact_mut(4) {
            let a = px[3] as u32;
            px[0] = ((rgb[0] as u32 * a + 127) / 255) as u8;
            px[1] = ((rgb[1] as u32 * a + 127) / 255) as u8;
            px[2] = ((rgb[2] as u32 * a + 127) / 255) as u8;
        }
    }
    pixmap.save_png(dst).map_err(|e| e.to_string())
}

fn rgba_to_pixmap(img: &image::RgbaImage) -> Option<tiny_skia::Pixmap> {
    let (w, h) = img.dimensions();
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for p in img.pixels() {
        let a = p[3] as u32;
        data.extend_from_slice(&[
            ((p[0] as u32 * a + 127) / 255) as u8,
            ((p[1] as u32 * a + 127) / 255) as u8,
            ((p[2] as u32 * a + 127) / 255) as u8,
            p[3],
        ]);
    }
    tiny_skia::Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(w, h)?)
}
