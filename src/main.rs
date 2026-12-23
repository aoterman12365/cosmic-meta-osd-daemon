#![allow(dead_code)]
mod bar;
mod config;
mod tray;
mod top_bars;
mod icons;
mod json_util;
mod protocols;
mod providers;
mod state;
mod system;

use crate::config::{config_path, load_config, BackendConfig};
use crate::icons::IconResolver;
use crate::providers::{select_provider, Provider, WorkspaceModel};
use crate::state::{Snapshot, WorkspaceInfo};
use crate::system::SystemSampler;
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::time::Duration;
use std::path::{Path, PathBuf};

const EV_KEY: u16 = 1;
const KEY_LEFTMETA: u16 = 125;
const KEY_RIGHTMETA: u16 = 126;

fn verbose() -> bool {
    std::env::args().any(|a| a == "-v" || a == "--verbose")
}

pub(crate) fn log(msg: &str) {
    if verbose() {
        eprintln!("meta-shell-daemon: {msg}");
    }
}

fn now_ms() -> i64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe {
        libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts);
    }
    ts.tv_sec * 1000 + ts.tv_nsec / 1_000_000
}

fn now_ms_u64() -> u64 {
    now_ms() as u64
}

fn runtime_dir() -> PathBuf {
    if let Ok(p) = std::env::var("META_SHELL_RUNTIME_DIR") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("meta-shell");
        }
    }
    PathBuf::from(format!("/tmp/meta-shell-{}", unsafe { libc::getuid() }))
}

fn set_mode(path: &Path, mode: u32) {
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
}

pub(crate) fn write_atomic(path: &Path, data: &str) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let mut f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(data.as_bytes())?;
    f.write_all(b"\n")?;
    f.sync_data().ok();
    set_mode(&tmp, 0o600);
    drop(f);
    fs::rename(&tmp, path)
}

fn meta_held_any(inputs: &[InputDev]) -> bool {
    inputs.iter().any(|d| d.meta_mask != 0)
}

#[derive(Clone, Debug)]
struct InputDev {
    path: PathBuf,
    sysid: String,
    #[allow(dead_code)]
    file: std::sync::Arc<File>,
    fd: RawFd,
    buf: Vec<u8>,
    meta_mask: u8,
}

fn device_sysid(path: &Path) -> String {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return String::new();
    };
    fs::canonicalize(format!("/sys/class/input/{name}"))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn device_capable_meta(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let cap = format!("/sys/class/input/{name}/device/capabilities/key");
    let Ok(text) = fs::read_to_string(cap) else {
        return false;
    };
    let words: Vec<u64> = text
        .split_whitespace()
        .filter_map(|t| u64::from_str_radix(t, 16).ok())
        .collect();
    if words.is_empty() {
        return false;
    }
    for code in [KEY_LEFTMETA, KEY_RIGHTMETA] {
        let idx = (code / 64) as usize;
        if idx >= words.len() {
            continue;
        }
        let word = words[words.len() - 1 - idx];
        if (word >> (code % 64)) & 1 != 0 {
            return true;
        }
    }
    false
}

fn close_input(inputs: &mut Vec<InputDev>, idx: usize) {
    let _ = inputs.swap_remove(idx);
}

fn scan_inputs(inputs: &mut Vec<InputDev>) {
    let mut i = 0;
    while i < inputs.len() {
        let exists = inputs[i].path.exists();
        let changed = exists && device_sysid(&inputs[i].path) != inputs[i].sysid;
        if !exists || changed {
            close_input(inputs, i);
        } else {
            i += 1;
        }
    }
    let Ok(rd) = fs::read_dir("/dev/input") else {
        return;
    };
    let mut paths: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("event"))
                .unwrap_or(false)
        })
        .collect();
    paths.sort();
    for path in paths {
        if inputs.iter().any(|d| d.path == path) {
            continue;
        }
        if !device_capable_meta(&path) {
            continue;
        }
        let Ok(file) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(&path)
        else {
            continue;
        };
        let fd = file.as_raw_fd();
        let sysid = device_sysid(&path);
        inputs.push(InputDev {
            path: path.clone(),
            sysid,
            file: std::sync::Arc::new(file),
            fd,
            buf: Vec::new(),
            meta_mask: 0,
        });
        log(&format!("input: watching {}", path.display()));
    }
}

fn drain_wake_fd(fd: RawFd) {
    let mut v: u64 = 0;
    loop {
        let n = unsafe { libc::read(fd, &mut v as *mut u64 as *mut libc::c_void, 8) };
        if n != 8 {
            break;
        }
    }
}

fn microphone_active() -> bool {
    let Ok(out) = std::process::Command::new("pactl")
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .args(["list", "source-outputs"])
        .output()
    else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let Ok(sources_out) = std::process::Command::new("pactl")
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .args(["list", "short", "sources"])
        .output()
    else {
        return false;
    };
    let mut source_names: std::collections::HashMap<i64, String> = std::collections::HashMap::new();
    if sources_out.status.success() {
        for line in String::from_utf8_lossy(&sources_out.stdout).lines() {
            let mut it = line.split_whitespace();
            let Some(idx) = it.next().and_then(|s| s.parse::<i64>().ok()) else { continue };
            let Some(name) = it.next() else { continue };
            source_names.insert(idx, name.to_string());
        }
    }
    parse_source_outputs_active(
        &String::from_utf8_lossy(&out.stdout),
        &source_names,
    )
}

fn parse_source_outputs_active(
    text: &str,
    source_names: &std::collections::HashMap<i64, String>,
) -> bool {
    for block in text.split("Source Output #").skip(1) {
        let mut source_idx: Option<i64> = None;
        let mut corked = false;
        for line in block.lines() {
            let line = line.trim();
            if let Some(v) = line.strip_prefix("Source:") {
                source_idx = v.trim().parse::<i64>().ok();
            } else if let Some(v) = line.strip_prefix("Corked:") {
                corked = v.trim().eq_ignore_ascii_case("yes");
            }
        }
        if corked {
            continue;
        }
        if let Some(idx) = source_idx {
            if let Some(name) = source_names.get(&idx) {
                let lower = name.to_ascii_lowercase();
                if lower.ends_with(".monitor") || lower.contains(".monitor") {
                    continue;
                }
            }
        }
        return true;
    }
    false
}

fn mako_notification_count() -> u32 {
    let Ok(out) = std::process::Command::new("makoctl")
        .args(["list", "-j"])
        .output()
    else {
        return 0;
    };
    if !out.status.success() {
        return 0;
    }
    serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout)
        .map(|v| v.len() as u32)
        .unwrap_or(0)
}

fn workspace_slot_matches(ws: &WorkspaceInfo, slot: &str) -> bool {
    if ws.name == slot {
        return true;
    }
    if ws.name.trim().is_empty() && ws.index.to_string() == slot {
        return true;
    }
    false
}

fn materialized_workspaces(
    snapshot: &Snapshot,
    cfg: &BackendConfig,
    model: WorkspaceModel,
) -> Vec<WorkspaceInfo> {
    let slots = if model == WorkspaceModel::Static {
        cfg.effective_workspace_slots()
    } else {
        Vec::new()
    };
    let mut out: Vec<WorkspaceInfo> = Vec::new();
    if slots.is_empty() {
        out = snapshot.workspaces.clone();
    } else {
        let mut remaining = snapshot.workspaces.clone();
        for (i, slot) in slots.iter().enumerate() {
            if let Some(pos) = remaining
                .iter()
                .position(|w| workspace_slot_matches(w, slot))
            {
                let mut ws = remaining.remove(pos);
                ws.index = i as i64 + 1;
                out.push(ws);
            } else {
                out.push(WorkspaceInfo {
                    id: -1_000_000 - i as i64,
                    index: i as i64 + 1,
                    name: slot.clone(),
                    active: false,
                    urgent: false,
                    hidden: false,
                    windows: Vec::new(),
                });
            }
        }
        for mut ws in remaining {
            if ws.index <= 0 {
                ws.index = out.len() as i64 + 1;
            }
            out.push(ws);
        }
    }
    if !snapshot.scratchpad.is_empty() {
        let next_id = out.iter().map(|w| w.id).max().unwrap_or(0).saturating_add(1);
        let next_index = out.iter().map(|w| w.index).max().unwrap_or(0).saturating_add(1);
        let name = if cfg.scratchpad_name.is_empty() {
            "scratch".to_string()
        } else {
            cfg.scratchpad_name.clone()
        };
        out.push(WorkspaceInfo {
            id: next_id,
            index: next_index,
            name,
            active: false,
            urgent: false,
            hidden: false,
            windows: snapshot.scratchpad.clone(),
        });
    }
    out
}

struct Daemon {
    provider: Box<dyn Provider>,
    provider_wake: Option<RawFd>,
    icon_resolver: IconResolver,
    state_path: PathBuf,
    icons_path: PathBuf,
    config_path: PathBuf,
    last_config_stat: Option<ConfigStat>,
    snapshot: Snapshot,
    snapshot_valid: bool,
    meta_held: bool,
    state_written: bool,
    last_state_key: String,
    seq: i64,
    last_state_write_ms: i64,
    last_icons_json: Option<String>,
    system_path: PathBuf,
    system_sampler: SystemSampler,
    system_check_at: i64,
    interests: Option<HashSet<String>>,
    refresh_at: Option<i64>,
    rescan_at: i64,
    icon_retry_at: i64,
    config_check_at: i64,
    inputs: Vec<InputDev>,
    control: Option<UnixListener>,
    bar_content: bar::BarContent,
    bar_content_cfg: serde_json::Value,
    bar_items_path: PathBuf,
    last_bar_items_json: Option<String>,
    bar_seq: i64,
    bar_dirty: bool,
    bar_tick_at: i64,
    notifications_check_at: i64,
    microphone_check_at: i64,
    last_system: Option<system::SystemSnapshot>,
    top_bars: top_bars::TopBars,
    top_bars_cfg: serde_json::Value,
    top_bars_path: PathBuf,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ConfigStat {
    ino: u64,
    size: u64,
    mtime: i64,
    mtime_ns: i64,
}

fn config_stat(path: &Path) -> Option<ConfigStat> {
    use std::os::unix::fs::MetadataExt;
    let md = fs::metadata(path).ok()?;
    Some(ConfigStat {
        ino: md.ino(),
        size: md.size(),
        mtime: md.mtime(),
        mtime_ns: md.mtime_nsec(),
    })
}

fn setup_control(runtime: &Path, verbose: bool) -> Option<UnixListener> {
    let path = runtime.join("control.sock");
    let _ = fs::remove_file(&path);
    match UnixListener::bind(&path) {
        Ok(listener) => {
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
            if let Err(e) = listener.set_nonblocking(true) {
                if verbose {
                    eprintln!("meta-shell-daemon: control nonblocking failed: {e}");
                }
            }
            Some(listener)
        }
        Err(e) => {
            if verbose {
                eprintln!("meta-shell-daemon: control socket failed: {e}");
            }
            None
        }
    }
}

impl Daemon {
    fn process_control(&mut self) {
        let mut requests: Vec<String> = Vec::new();
        if let Some(listener) = &self.control {
            loop {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
                        let _ = stream.set_nonblocking(false);
                        let mut buf = Vec::new();
                        let mut tmp = [0u8; 4096];
                        loop {
                            match stream.read(&mut tmp) {
                                Ok(0) => break,
                                Ok(n) => {
                                    buf.extend_from_slice(&tmp[..n]);
                                    if buf.len() >= 8192 || buf.contains(&b'\n') {
                                        break;
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                        if let Ok(text) = String::from_utf8(buf) {
                            for line in text.lines() {
                                let line = line.trim();
                                if !line.is_empty() {
                                    requests.push(line.to_string());
                                }
                            }
                        }
                        let _ = stream.write_all(b"ok\n");
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => break,
                }
            }
        }
        for line in requests {
            self.handle_control_request(&line);
        }
    }

    fn handle_control_request(&mut self, line: &str) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            log(&format!("control: invalid json: {line}"));
            return;
        };
        let action = crate::json_util::j_str(&v, "action").unwrap_or("");
        match action {
            "refresh" => {
                self.fetch_and_apply();
                self.write_state(false);
            }
            "set_interests" => {
                let mut next = HashSet::new();
                if let Some(arr) = v.get("metrics").and_then(|x| x.as_array()) {
                    for item in arr {
                        if let Some(s) = item.as_str() {
                            if matches!(s, "battery" | "temperature" | "cpu" | "memory" | "network" | "volume") {
                                next.insert(s.to_string());
                            }
                        }
                    }
                }
                let changed = self.interests.as_ref() != Some(&next);
                self.interests = Some(next);
                if changed {
                    self.write_system();
                }
            }
            "focus_window" => {
                let id = crate::json_util::j_str(&v, "id").unwrap_or("").to_string();
                match self.provider.focus_window(&id) {
                    Ok(()) => {
                        log(&format!("control: focus window id={id}"));
                        self.fetch_and_apply();
                        self.write_state(false);
                    }
                    Err(e) => log(&format!("control: focus window failed: {e}")),
                }
            }
            "trigger_alert" => {
                let widget = crate::json_util::j_str(&v, "widget")
                    .or_else(|| crate::json_util::j_str(&v, "name"))
                    .unwrap_or("")
                    .to_string();
                if self.bar_content.trigger(&self.bar_content_cfg, &widget) {
                    log(&format!("control: trigger alert widget={widget}"));
                    self.bar_dirty = true;
                    self.write_bar_items();
                }
            }
            "activate_workspace" => {
                let id = crate::json_util::j_i64(&v, "id", 0);
                let name = crate::json_util::j_str(&v, "name").unwrap_or("").to_string();
                match self.provider.activate_workspace(id, &name) {
                    Ok(()) => {
                        log(&format!("control: activate workspace id={id} name={name}"));
                        self.fetch_and_apply();
                        self.write_state(false);
                    }
                    Err(e) => log(&format!("control: activate workspace failed: {e}")),
                }
            }
            other => log(&format!("control: unknown action {other}")),
        }
    }

    fn ensure_icons(&mut self) {
        if !self.snapshot_valid {
            return;
        }
        self.icon_resolver
            .ensure_for_snapshot(&self.snapshot, now_ms_u64());
        self.write_icons_if_changed();
    }

    fn write_icons_if_changed(&mut self) {
        let json = self.icon_resolver.json();
        if self.last_icons_json.as_deref() != Some(json.as_str()) {
            if let Err(e) = write_atomic(&self.icons_path, &json) {
                log(&format!("write icons.json failed: {e}"));
            } else {
                self.last_icons_json = Some(json);
            }
        }
    }

    fn state_key(&self) -> String {
        let workspaces = materialized_workspaces(&self.snapshot, self.icon_resolver.config(), self.provider.workspace_model());
        serde_json::to_string(&(&workspaces, self.meta_held, self.snapshot.fullscreen)).unwrap_or_default()
    }

    fn write_state(&mut self, force: bool) {
        let key = self.state_key();
        if !force && self.state_written && key == self.last_state_key {
            return;
        }
        let workspaces = materialized_workspaces(&self.snapshot, self.icon_resolver.config(), self.provider.workspace_model());
        let value = serde_json::json!({
            "version": 1,
            "seq": self.seq + 1,
            "updated_ms": now_ms(),
            "compositor": self.provider.name(),
            "pid": std::process::id(),
            "meta_held": self.meta_held,
            "fullscreen": self.snapshot.fullscreen,
            "workspaces": workspaces,
        });
        let Ok(text) = serde_json::to_string(&value) else {
            return;
        };
        if let Err(e) = write_atomic(&self.state_path, &text) {
            log(&format!("write state.json failed: {e}"));
            return;
        }
        self.seq += 1;
        self.last_state_key = key;
        self.state_written = true;
        self.last_state_write_ms = now_ms();
    }

    fn fetch_and_apply(&mut self) {
        match self.provider.fetch() {
            Ok(snap) => {
                self.snapshot = snap;
                self.snapshot_valid = true;
                self.ensure_icons();
                self.bar_dirty = true;
            }
            Err(e) => log(&format!("fetch failed: {e}")),
        }
    }

    fn refresh_and_write(&mut self) {
        self.fetch_and_apply();
        self.write_state(false);
    }

    fn set_meta_held(&mut self, held: bool) {
        if held == self.meta_held {
            return;
        }
        self.meta_held = held;
        if held {
            self.fetch_and_apply();
            self.write_state(false);
            self.refresh_at = Some(now_ms() + 1000);
        } else {
            self.write_state(false);
            self.refresh_at = None;
        }
    }

    fn process_input_fd(&mut self, idx: usize) {
        let mut tmp = [0u8; 4096];
        let n = {
            let mut f = self.inputs[idx].file.clone();
            // File is Arc<File>; use raw fd read instead of &File Read to keep nonblocking.
            let _ = &mut f;
            unsafe {
                libc::read(
                    self.inputs[idx].fd,
                    tmp.as_mut_ptr() as *mut libc::c_void,
                    tmp.len(),
                )
            }
        };
        if n <= 0 {
            return;
        }
        let n = n as usize;
        self.inputs[idx].buf.extend_from_slice(&tmp[..n]);
        let mut changed = false;
        loop {
            if self.inputs[idx].buf.len() < 24 {
                break;
            }
            let ev: [u8; 24] = self.inputs[idx].buf[..24].try_into().unwrap();
            self.inputs[idx].buf.drain(..24);
            let typ = u16::from_ne_bytes([ev[16], ev[17]]);
            let code = u16::from_ne_bytes([ev[18], ev[19]]);
            let val = i32::from_ne_bytes([ev[20], ev[21], ev[22], ev[23]]);
            if typ != EV_KEY {
                continue;
            }
            if code == KEY_LEFTMETA || code == KEY_RIGHTMETA {
                let bit = if code == KEY_LEFTMETA { 1 } else { 2 };
                if val == 1 {
                    self.inputs[idx].meta_mask |= bit;
                    changed = true;
                } else if val == 0 {
                    self.inputs[idx].meta_mask &= !bit;
                    changed = true;
                }
            } else if val == 0 || val == 1 {
                if self.meta_held {
                    let target = now_ms() + 60;
                    if self.refresh_at.map(|t| target < t).unwrap_or(true) {
                        self.refresh_at = Some(target);
                    }
                }
            }
        }
        if changed {
            let held = meta_held_any(&self.inputs);
            self.set_meta_held(held);
        }
    }

    fn check_config(&mut self, force: bool) {
        let st = config_stat(&self.config_path);
        if !force && st == self.last_config_stat {
            return;
        }
        self.last_config_stat = st;
        let cfg: BackendConfig = load_config(&self.config_path);
        let new_bc = cfg.bar_content.clone();
        let bc_changed = new_bc != self.bar_content_cfg;
        let new_tb = cfg.top_bars.clone();
        let tb_changed = new_tb != self.top_bars_cfg;
        let changed = self.icon_resolver.configure(cfg);
        if bc_changed {
            self.bar_content_cfg = new_bc;
            self.bar_dirty = true;
            self.notifications_check_at = 0;
            self.microphone_check_at = 0;
        }
        if tb_changed {
            self.top_bars_cfg = new_tb;
            self.top_bars.configure(self.top_bars_cfg.clone());
            if let Some(sys) = self.last_system.clone() {
                self.write_top_bars(&sys);
            }
        }
        if verbose() || changed || bc_changed {
            log(&format!(
                "backend config: icon_px={} theme={} changed={}",
                self.icon_resolver.config().icon_px,
                if self.icon_resolver.config().icon_theme.is_empty() {
                    "(auto)"
                } else {
                    &self.icon_resolver.config().icon_theme
                },
                changed
            ));
        }
        if changed || bc_changed {
            self.ensure_icons();
            self.write_icons_if_changed();
            self.write_state(false);
            if bc_changed {
                self.write_bar_items();
            }
        }
    }

    fn write_system(&mut self) {
        let bar_metrics = if crate::json_util::j_bool(&self.bar_content_cfg, "enabled", true) {
            bar::BarContent::needed_metrics(&self.bar_content_cfg)
        } else {
            std::collections::HashSet::new()
        };
        let mut top_metrics = top_bars::TopBars::needed_metrics(&self.top_bars_cfg);
        top_metrics.extend(bar_metrics);
        let merged: Option<HashSet<String>> = match &self.interests {
            None => None,
            Some(front) => Some(front.union(&top_metrics).cloned().collect()),
        };
        if let Some(set) = &merged {
            if set.is_empty() {
                return;
            }
        }
        let snap = self.system_sampler.sample(now_ms(), merged.as_ref());
        self.last_system = Some(snap.clone());
        self.bar_dirty = true;
        self.write_top_bars(&snap);
        let Ok(text) = serde_json::to_string(&snap) else {
            return;
        };
        if let Err(e) = write_atomic(&self.system_path, &text) {
            log(&format!("write system.json failed: {e}"));
        }
    }

    fn write_top_bars(&mut self, sys: &system::SystemSnapshot) {
        if let Err(e) = self.top_bars.write_if_changed(&self.top_bars_path, sys, now_ms()) {
            log(&format!("write top-bars.json failed: {e}"));
        }
    }

    fn poll_microphone(&mut self) {
        let active = if bar::BarContent::needs_microphone(&self.bar_content_cfg) {
            microphone_active()
        } else {
            false
        };
        if self.bar_content.set_microphone_active(active) {
            self.bar_dirty = true;
        }
    }

    fn poll_notifications(&mut self) {
        let count = if bar::BarContent::needs_notifications(&self.bar_content_cfg) {
            mako_notification_count()
        } else {
            0
        };
        if self.bar_content.set_notifications_count(count) {
            self.bar_dirty = true;
        }
    }

    fn write_bar_items(&mut self) {
        let Some(sys) = self.last_system.clone() else {
            return;
        };
        let items = self
            .bar_content
            .collect(&self.bar_content_cfg, &sys, &self.snapshot, now_ms());
        let Ok(items_key) = serde_json::to_string(&items) else {
            return;
        };
        if self.last_bar_items_json.as_deref() == Some(items_key.as_str()) {
            return;
        }
        self.bar_seq += 1;
        let value = serde_json::json!({
            "version": 1,
            "seq": self.bar_seq,
            "updated_ms": now_ms(),
            "items": items,
        });
        let Ok(text) = serde_json::to_string(&value) else {
            return;
        };
        if let Err(e) = write_atomic(&self.bar_items_path, &text) {
            log(&format!("write bar-items.json failed: {e}"));
            return;
        }
        self.last_bar_items_json = Some(items_key);
    }

    fn run(&mut self) {
        scan_inputs(&mut self.inputs);
        self.rescan_at = now_ms() + 2000;
        self.icon_retry_at = now_ms() + 10_000;
        self.config_check_at = now_ms() + 1000;
        self.system_check_at = now_ms() + self.icon_resolver.config().system_poll_ms as i64;
        self.check_config(true);
        self.ensure_icons();
        self.write_icons_if_changed();
        self.fetch_and_apply();
        self.write_state(false);
        self.write_system();
        self.poll_notifications();
        self.poll_microphone();
        self.write_bar_items();
        self.bar_dirty = false;
        self.bar_tick_at = now_ms() + 1000;
        self.notifications_check_at = now_ms() + 1000;
        self.microphone_check_at = now_ms() + 1000;

        loop {
            let now = now_ms();
            if now >= self.bar_tick_at {
                self.bar_dirty = true;
                self.bar_tick_at = now + 1000;
            }
            if now >= self.notifications_check_at {
                self.poll_notifications();
                self.notifications_check_at = now + 1000;
            }
            if now >= self.microphone_check_at {
                self.poll_microphone();
                self.microphone_check_at = now + 1000;
            }
            if self.bar_dirty {
                self.write_bar_items();
                self.bar_dirty = false;
            }
            if now >= self.system_check_at {
                self.write_system();
                let interval = self.icon_resolver.config().system_poll_ms as i64;
                self.system_check_at = now + interval.max(500);
            }
            if now >= self.config_check_at {
                self.check_config(false);
                self.config_check_at = now + 1000;
            }
            if now >= self.rescan_at {
                scan_inputs(&mut self.inputs);
                if self.meta_held && !meta_held_any(&self.inputs) {
                    self.set_meta_held(false);
                }
                self.rescan_at = now + 2000;
            }
            if now >= self.icon_retry_at {
                self.ensure_icons();
                self.icon_retry_at = now + 10_000;
            }
            if self.meta_held {
                if let Some(t) = self.refresh_at {
                    if now >= t {
                        self.refresh_at = None;
                        self.refresh_and_write();
                        if self.meta_held {
                            self.refresh_at = Some(now + 1000);
                        }
                    }
                }
                if now - self.last_state_write_ms >= 1000 {
                    self.write_state(true);
                }
            }

            let mut pfds: Vec<libc::pollfd> = Vec::new();
            let wake_idx = if let Some(fd) = self.provider_wake {
                pfds.push(libc::pollfd { fd, events: libc::POLLIN, revents: 0 });
                Some(pfds.len() - 1)
            } else {
                None
            };
            let control_idx = if let Some(listener) = &self.control {
                pfds.push(libc::pollfd {
                    fd: listener.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                });
                Some(pfds.len() - 1)
            } else {
                None
            };
            let input_start = pfds.len();
            for d in &self.inputs {
                pfds.push(libc::pollfd { fd: d.fd, events: libc::POLLIN, revents: 0 });
            }
            let mut next = self
                .rescan_at
                .min(self.icon_retry_at)
                .min(self.config_check_at)
                .min(self.system_check_at)
                .min(self.bar_tick_at)
                .min(self.notifications_check_at)
                .min(self.microphone_check_at);
            if self.meta_held {
                if let Some(t) = self.refresh_at {
                    next = next.min(t);
                }
                next = next.min(self.last_state_write_ms + 1000);
            }
            let timeout = (next - now).clamp(0, 2000) as i32;
            let ret = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, timeout) };
            if ret < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if let Some(ci) = control_idx {
                if pfds[ci].revents & libc::POLLIN != 0 {
                    self.process_control();
                }
            }
            if let Some(wi) = wake_idx {
                if pfds[wi].revents & libc::POLLIN != 0 {
                    if let Some(fd) = self.provider_wake {
                        drain_wake_fd(fd);
                    }
                    self.refresh_and_write();
                }
            }
            let polled = pfds.len() - input_start;
            for idx in (0..polled).rev() {
                if idx >= self.inputs.len() {
                    continue;
                }
                let rev = pfds[input_start + idx].revents;
                if rev & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                    close_input(&mut self.inputs, idx);
                    let held = meta_held_any(&self.inputs);
                    self.set_meta_held(held);
                } else if rev & libc::POLLIN != 0 {
                    self.process_input_fd(idx);
                }
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut forced: Option<String> = None;
    let mut dump = false;
    let mut dump_system = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--provider" if i + 1 < args.len() => {
                forced = Some(args[i + 1].clone());
                i += 2;
            }
            "--dump" => {
                dump = true;
                i += 1;
            }
            "--dump-system" => {
                dump_system = true;
                i += 1;
            }
            "-v" | "--verbose" => i += 1,
            _ => {
                eprintln!(
                    "usage: meta-shell-daemon [--provider NAME] [--dump] [--dump-system] [-v]"
                );
                std::process::exit(2);
            }
        }
    }
    if dump_system {
        let mut sampler = SystemSampler::new();
        let snap = sampler.sample(now_ms(), None);
        println!("{}", serde_json::to_string(&snap).unwrap_or_else(|_| "{}".into()));
        return;
    }
    let Some(mut provider) = select_provider(forced.as_deref()) else {
        if verbose() {
            eprintln!("meta-shell-daemon: no supported compositor provider found");
        }
        if dump {
            std::process::exit(1);
        }
        return;
    };
    if let Err(e) = provider.start() {
        eprintln!("provider start failed: {e}");
        std::process::exit(1);
    }
    if dump {
        let cfg = load_config(&config_path());
        match provider.fetch() {
            Ok(snap) => {
                let workspaces = materialized_workspaces(&snap, &cfg, provider.workspace_model());
                let v = serde_json::json!({"workspaces": workspaces});
                println!("{}", v);
                return;
            }
            Err(e) => {
                eprintln!("provider fetch failed: {e}");
                std::process::exit(1);
            }
        }
    }

    let runtime = runtime_dir();
    if let Err(e) = fs::create_dir_all(&runtime) {
        eprintln!("cannot create {}: {e}", runtime.display());
        std::process::exit(1);
    }
    set_mode(&runtime, 0o700);
    let state_path = runtime.join("state.json");
    let icons_path = runtime.join("icons.json");
    let system_path = runtime.join("system.json");
    let bar_items_path = runtime.join("bar-items.json");
    let top_bars_path = runtime.join("top-bars.json");
    let cfg_path = config_path();
    let cfg = load_config(&cfg_path);
    let icon_resolver = IconResolver::new(&runtime, cfg);
    let provider_wake = provider.wake_fd();
    let control = setup_control(&runtime, verbose());
    let mut daemon = Daemon {
        provider,
        provider_wake,
        icon_resolver,
        state_path,
        icons_path,
        config_path: cfg_path,
        last_config_stat: None,
        snapshot: Snapshot::default(),
        snapshot_valid: false,
        meta_held: false,
        state_written: false,
        last_state_key: String::new(),
        seq: 0,
        last_state_write_ms: 0,
        last_icons_json: None,
        system_path,
        system_sampler: SystemSampler::new(),
        system_check_at: 0,
        interests: None,
        refresh_at: None,
        rescan_at: 0,
        icon_retry_at: 0,
        config_check_at: 0,
        inputs: Vec::new(),
        control,
        bar_content: bar::BarContent::new(),
        bar_content_cfg: serde_json::Value::Null,
        bar_items_path,
        last_bar_items_json: None,
        bar_seq: 0,
        bar_dirty: false,
        bar_tick_at: 0,
        notifications_check_at: 0,
        microphone_check_at: 0,
        last_system: None,
        top_bars: top_bars::TopBars::new(),
        top_bars_cfg: serde_json::Value::Null,
        top_bars_path,
    };
    log(&format!(
        "provider={} runtime={} config={}",
        daemon.provider.name(),
        runtime.display(),
        daemon.config_path.display()
    ));
    tray::start(runtime.clone(), daemon.config_path.clone());
    daemon.run();
}

#[cfg(test)]
mod workspace_tests {
    use super::*;
    use crate::providers::WorkspaceModel;
    use crate::state::WindowInfo;

    fn ws(id: i64, index: i64, name: &str) -> WorkspaceInfo {
        WorkspaceInfo {
            id,
            index,
            name: name.to_string(),
            active: index == 1,
            urgent: false,
            hidden: false,
            windows: Vec::new(),
        }
    }

    fn cfg_with_slots() -> BackendConfig {
        BackendConfig {
            workspace_slots: vec!["1", "2", "3", "4", "5", "6", "7", "8"]
                .into_iter()
                .map(String::from)
                .collect(),
            ..BackendConfig::default()
        }
    }

    #[test]
    fn dynamic_workspace_provider_ignores_slots() {
        let snap = Snapshot {
            workspaces: vec![ws(1, 1, ""), ws(2, 2, ""), ws(3, 3, "")],
            ..Snapshot::default()
        };
        let out = materialized_workspaces(&snap, &cfg_with_slots(), WorkspaceModel::Dynamic);
        assert_eq!(out.len(), 3);
        assert!(out.iter().all(|w| w.id > 0));
        assert_eq!(out.iter().map(|w| w.index).collect::<Vec<_>>(), vec![1, 2, 3]);
    }

    #[test]
    fn static_workspace_provider_still_synthesizes_slots() {
        let snap = Snapshot {
            workspaces: vec![ws(1, 1, "1"), ws(2, 2, "2")],
            ..Snapshot::default()
        };
        let out = materialized_workspaces(&snap, &cfg_with_slots(), WorkspaceModel::Static);
        assert_eq!(out.len(), 8);
        assert_eq!(out[0].id, 1);
        assert_eq!(out[1].id, 2);
        assert_eq!(out[2].id, -1_000_002);
        assert!(out[2].windows.is_empty());
    }

    #[test]
    fn microphone_parser_ignores_monitor_and_corked() {
        let map = std::collections::HashMap::from([
            (10i64, "alsa_output.pci.monitor".to_string()),
            (11i64, "alsa_input.pci.mic".to_string()),
        ]);
        let monitor = "Source Output #1\n\tSource: 10\n\tCorked: no\n";
        assert!(!parse_source_outputs_active(monitor, &map));
        let mic = "Source Output #1\n\tSource: 11\n\tCorked: no\n";
        assert!(parse_source_outputs_active(mic, &map));
        let corked = "Source Output #1\n\tSource: 11\n\tCorked: yes\n";
        assert!(!parse_source_outputs_active(corked, &map));
    }

    #[test]
    fn scratchpad_is_appended_for_dynamic_provider() {
        let mut snap = Snapshot {
            workspaces: vec![ws(1, 1, ""), ws(2, 2, "")],
            ..Snapshot::default()
        };
        let mut scratch = WindowInfo::default();
        scratch.id = "s1".into();
        scratch.app_id = "foot".into();
        snap.scratchpad.push(scratch);
        let mut cfg = BackendConfig::default();
        cfg.scratchpad_name = "scratch".into();
        let out = materialized_workspaces(&snap, &cfg, WorkspaceModel::Dynamic);
        assert_eq!(out.len(), 3);
        assert_eq!(out[2].name, "scratch");
        assert_eq!(out[2].windows.len(), 1);
        assert_eq!(out[2].id, 3);
    }
}
