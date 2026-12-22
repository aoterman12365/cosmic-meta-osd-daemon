mod cosmic;
mod hyprland;
mod mango;
mod niri;
mod sway;

use crate::state::Snapshot;
use std::os::fd::RawFd;

pub type PResult<T> = Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceModel {
    /// Compositor creates/removes workspaces dynamically (e.g. niri, Hyprland).
    /// Use the compositor's workspace list as-is; never synthesize slot entries.
    Dynamic,
    /// Compositor removes empty workspaces and benefits from configured static
    /// workspace slots (e.g. sway/scroll).
    Static,
}

pub trait Provider: Send {
    fn name(&self) -> &'static str;
    fn workspace_model(&self) -> WorkspaceModel {
        WorkspaceModel::Dynamic
    }
    fn start(&mut self) -> PResult<()> {
        Ok(())
    }
    fn fetch(&mut self) -> PResult<Snapshot>;
    fn activate_workspace(&mut self, _id: i64, _name: &str) -> PResult<()> {
        Err("workspace activation unsupported".into())
    }
    fn focus_window(&mut self, _id: &str) -> PResult<()> {
        Err("window focus unsupported".into())
    }
    fn wake_fd(&self) -> Option<RawFd> {
        None
    }
}

pub fn runtime_socket_pattern(prefix: &str, suffix: &str) -> Option<std::path::PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    let rd = std::fs::read_dir(dir).ok()?;
    for ent in rd.flatten() {
        let name = ent.file_name().to_string_lossy().into_owned();
        if name.starts_with(prefix) && name.ends_with(suffix) {
            let p = ent.path();
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

pub fn ensure_socket_env(pattern_prefix: &str, pattern_suffix: &str, env_name: &str) {
    if let Ok(v) = std::env::var(env_name) {
        if !v.is_empty() && std::path::Path::new(&v).exists() {
            return;
        }
    }
    if let Some(p) = runtime_socket_pattern(pattern_prefix, pattern_suffix) {
        std::env::set_var(env_name, p);
    }
}

pub fn command_exists(name: &str) -> bool {
    if name.contains('/') {
        return std::path::Path::new(name).is_file();
    }
    let path = std::env::var("PATH")
        .unwrap_or_else(|_| "/run/current-system/sw/bin:/usr/local/bin:/usr/bin:/bin".into());
    for dir in path.split(':') {
        if std::path::Path::new(dir).join(name).is_file() {
            return true;
        }
    }
    false
}

pub fn desktop_lower() -> String {
    std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_ascii_lowercase()
}

pub fn select_provider(forced: Option<&str>) -> Option<Box<dyn Provider>> {
    let name = if let Some(f) = forced {
        f.to_string()
    } else if let Ok(f) = std::env::var("COSMIC_META_OSD_PROVIDER") {
        if !f.is_empty() { f } else { auto_name() }
    } else {
        auto_name()
    };
    match name.as_str() {
        "cosmic" => cosmic::CosmicProvider::new().map(|p| Box::new(p) as Box<dyn Provider>),
        "niri" => Some(Box::new(niri::NiriProvider)),
        "sway" => Some(Box::new(sway::SwayProvider)),
        "hyprland" => Some(Box::new(hyprland::HyprlandProvider)),
        "mango" => Some(Box::new(mango::MangoProvider)),
        _ => None,
    }
}

fn auto_name() -> String {
    let d = desktop_lower();
    if d.contains("cosmic") {
        return "cosmic".into();
    }
    if d.contains("niri") || std::env::var("NIRI_SOCKET").is_ok() {
        ensure_socket_env("niri.", ".sock", "NIRI_SOCKET");
        if d.contains("niri") || std::env::var("NIRI_SOCKET").is_ok() {
            return "niri".into();
        }
    }
    if d.contains("hyprland") || std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok() {
        return "hyprland".into();
    }
    if d.contains("mango") || std::env::var("MANGO_INSTANCE_SIGNATURE").is_ok() {
        ensure_socket_env("mango-", ".sock", "MANGO_INSTANCE_SIGNATURE");
        return "mango".into();
    }
    if d.contains("sway") || d.contains("scroll") || std::env::var("SWAYSOCK").is_ok() || std::env::var("SCROLLSOCK").is_ok() {
        return "sway".into();
    }
    if runtime_socket_pattern("niri.", ".sock").is_some() {
        ensure_socket_env("niri.", ".sock", "NIRI_SOCKET");
        return "niri".into();
    }
    if runtime_socket_pattern("sway-ipc.", ".sock").is_some() || runtime_socket_pattern("scroll-ipc.", ".sock").is_some() {
        return "sway".into();
    }
    if runtime_socket_pattern("mango-", ".sock").is_some() {
        ensure_socket_env("mango-", ".sock", "MANGO_INSTANCE_SIGNATURE");
        return "mango".into();
    }
    String::new()
}
