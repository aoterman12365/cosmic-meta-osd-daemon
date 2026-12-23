mod color;
mod gen;

use gen::{build_root, GenConfig, Icons, MediaFile, OsdData, TrayFile};
use meta_shell_common::runtime::{
    ensure_runtime_dir, frontend_config_path, log, now_ms, read_file_limited, write_atomic,
};
use meta_shell_common::state::Snapshot;
use meta_shell_common::watch::DirWatcher;
use meta_shell_system::{
    BatteryInfo, CpuInfo, MemoryInfo, NetworkInfo, SystemSnapshot, TemperatureInfo, VolumeInfo,
};
use serde_json::json;
use std::thread;
use std::time::Duration;

fn default_system() -> SystemSnapshot {
    SystemSnapshot {
        version: 2,
        updated_ms: 0,
        battery: BatteryInfo::default(),
        temperature: TemperatureInfo::default(),
        cpu: CpuInfo::default(),
        memory: MemoryInfo::default(),
        network: NetworkInfo::default(),
        volume: VolumeInfo::default(),
    }
}

fn main() {
    let runtime = ensure_runtime_dir().unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let cfg_path = frontend_config_path();
    let cfg_name = cfg_path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config.json".into());
    let out_path = runtime.join("osd-ui.json");
    let state_path = runtime.join("state.json");
    let icons_path = runtime.join("icons.json");
    let system_path = runtime.join("system.json");
    let tray_path = runtime.join("tray.json");
    let media_path = runtime.join("media.json");

    let mut cfg = GenConfig::parse(
        &read_file_limited(&cfg_path, 2 * 1024 * 1024).unwrap_or_default(),
    );
    let mut state = read_file_limited(&state_path, 4 * 1024 * 1024)
        .and_then(|t| serde_json::from_str::<Snapshot>(&t).ok())
        .unwrap_or_default();
    let mut icons = read_file_limited(&icons_path, 4 * 1024 * 1024)
        .map(|t| Icons::parse(&t))
        .unwrap_or_default();
    let mut system = read_file_limited(&system_path, 2 * 1024 * 1024)
        .and_then(|t| serde_json::from_str::<SystemSnapshot>(&t).ok())
        .unwrap_or_else(default_system);
    let mut tray: Option<TrayFile> = read_file_limited(&tray_path, 4 * 1024 * 1024)
        .and_then(|t| serde_json::from_str::<TrayFile>(&t).ok());
    let mut media: Option<MediaFile> = read_file_limited(&media_path, 2 * 1024 * 1024)
        .and_then(|t| serde_json::from_str::<MediaFile>(&t).ok());

    let mut watcher = DirWatcher::new(&[
        runtime.clone(),
        cfg_path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| runtime.clone()),
    ]);
    if watcher.is_none() {
        log("inotify unavailable; falling back to 250ms polling");
    }
    let mut seq = 0i64;
    let mut last_key = String::new();
    let mut dirty = true;
    let mut system_fresh = system.updated_ms > 0
        && (now_ms() - system.updated_ms).abs() <= 5000;
    let mut next_stale_check = if system_fresh {
        system.updated_ms + 5001
    } else {
        now_ms() + 1000
    };
    log("started OSD generator");

    loop {
        let now = now_ms();
        let fresh_now = system.updated_ms > 0 && (now - system.updated_ms).abs() <= 5000;
        if fresh_now != system_fresh {
            system_fresh = fresh_now;
            dirty = true;
        }
        if dirty {
            let data = OsdData {
                cfg: &cfg,
                state: &state,
                system: &system,
                system_fresh,
                tray: tray.as_ref(),
                icons: &icons,
                media: media.as_ref(),
            };
            let root = build_root(&data);
            let spec = root.map(|root| json!({ "version": 1, "root": root }));
            let key = spec
                .as_ref()
                .map(|v| v.to_string())
                .unwrap_or_else(|| "null".into());
            if key != last_key {
                seq += 1;
                let file = json!({
                    "version": 1,
                    "seq": seq,
                    "updated_ms": now,
                    "spec": spec,
                });
                let text = serde_json::to_string(&file).unwrap_or_else(|_| "{}".into());
                if let Err(e) = write_atomic(&out_path, &text) {
                    log(&format!("write osd-ui.json failed: {e}"));
                } else {
                    last_key = key;
                }
            }
            dirty = false;
            next_stale_check = if system_fresh {
                system.updated_ms + 5001
            } else {
                now + 1000
            };
        }

        let names: Vec<String> = if let Some(w) = watcher.as_mut() {
            let timeout = (next_stale_check - now_ms()).clamp(20, 5000) as i32;
            let mut pfd = libc::pollfd {
                fd: w.fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let ret = unsafe { libc::poll(&mut pfd, 1, timeout) };
            if ret > 0 && pfd.revents & libc::POLLIN != 0 {
                w.drain()
            } else {
                Vec::new()
            }
        } else {
            thread::sleep(Duration::from_millis(250));
            vec!["*".into()]
        };

        if names.is_empty() {
            continue;
        }
        let all = names.iter().any(|n| n == "*");
        let has = |file: &str| all || names.iter().any(|n| n == file);
        let mut changed = false;
        if has(&cfg_name) {
            if let Some(text) = read_file_limited(&cfg_path, 2 * 1024 * 1024) {
                cfg = GenConfig::parse(&text);
                changed = true;
                log("reloaded OSD config");
            }
        }
        if has("state.json") {
            state = read_file_limited(&state_path, 4 * 1024 * 1024)
                .and_then(|t| serde_json::from_str::<Snapshot>(&t).ok())
                .unwrap_or_default();
            changed = true;
        }
        if has("icons.json") {
            icons = read_file_limited(&icons_path, 4 * 1024 * 1024)
                .map(|t| Icons::parse(&t))
                .unwrap_or_default();
            changed = true;
        }
        if has("system.json") {
            system = read_file_limited(&system_path, 2 * 1024 * 1024)
                .and_then(|t| serde_json::from_str::<SystemSnapshot>(&t).ok())
                .unwrap_or_else(default_system);
            system_fresh = system.updated_ms > 0
                && (now_ms() - system.updated_ms).abs() <= 5000;
            next_stale_check = if system_fresh {
                system.updated_ms + 5001
            } else {
                now_ms() + 1000
            };
            changed = true;
        }
        if has("tray.json") {
            tray = read_file_limited(&tray_path, 4 * 1024 * 1024)
                .and_then(|t| serde_json::from_str::<TrayFile>(&t).ok());
            changed = true;
        }
        if has("media.json") {
            media = read_file_limited(&media_path, 2 * 1024 * 1024)
                .and_then(|t| serde_json::from_str::<MediaFile>(&t).ok());
            changed = true;
        }
        if changed || all {
            dirty = true;
        }
    }
}
