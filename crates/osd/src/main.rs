mod color;
mod gen;

use gen::{build_root, GenConfig, Icons, MediaFile, OsdData, TrayFile};
use meta_shell_common::runtime::{
    ensure_runtime_dir, file_stat, frontend_config_path, log, now_ms, read_file_limited,
    write_atomic, FileStat,
};
use meta_shell_common::state::Snapshot;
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
    let out_path = runtime.join("osd-ui.json");
    let state_path = runtime.join("state.json");
    let icons_path = runtime.join("icons.json");
    let system_path = runtime.join("system.json");
    let tray_path = runtime.join("tray.json");
    let media_path = runtime.join("media.json");

    let mut cfg = GenConfig::parse(
        &read_file_limited(&cfg_path, 2 * 1024 * 1024).unwrap_or_default(),
    );
    let mut cfg_stat: Option<FileStat> = file_stat(&cfg_path);
    let mut state_stat: Option<FileStat> = file_stat(&state_path);
    let mut icons_stat: Option<FileStat> = file_stat(&icons_path);
    let mut system_stat: Option<FileStat> = file_stat(&system_path);
    let mut tray_stat: Option<FileStat> = file_stat(&tray_path);
    let mut media_stat: Option<FileStat> = file_stat(&media_path);

    let mut state = read_file_limited(&state_path, 4 * 1024 * 1024)
        .and_then(|t| serde_json::from_str::<Snapshot>(&t).ok())
        .unwrap_or_default();
    let mut icons = read_file_limited(&icons_path, 4 * 1024 * 1024)
        .map(|t| Icons::parse(&t))
        .unwrap_or_default();
    let mut system = default_system();
    let mut tray: Option<TrayFile> = read_file_limited(&tray_path, 4 * 1024 * 1024)
        .and_then(|t| serde_json::from_str::<TrayFile>(&t).ok());
    let mut media: Option<MediaFile> = read_file_limited(&media_path, 2 * 1024 * 1024)
        .and_then(|t| serde_json::from_str::<MediaFile>(&t).ok());

    let mut seq = 0i64;
    let mut last_key = String::new();
    log("started OSD generator");

    loop {
        let now = now_ms();

        let st = file_stat(&cfg_path);
        if st != cfg_stat {
            cfg_stat = st;
            if let Some(text) = read_file_limited(&cfg_path, 2 * 1024 * 1024) {
                cfg = GenConfig::parse(&text);
                log("reloaded OSD config");
            }
        }
        let st = file_stat(&state_path);
        if st != state_stat {
            state_stat = st;
            if let Some(text) = read_file_limited(&state_path, 4 * 1024 * 1024) {
                if let Ok(v) = serde_json::from_str::<Snapshot>(&text) {
                    state = v;
                }
            } else {
                state = Snapshot::default();
            }
        }
        let st = file_stat(&icons_path);
        if st != icons_stat {
            icons_stat = st;
            icons = read_file_limited(&icons_path, 4 * 1024 * 1024)
                .map(|t| Icons::parse(&t))
                .unwrap_or_default();
        }
        let st = file_stat(&system_path);
        if st != system_stat {
            system_stat = st;
            system = read_file_limited(&system_path, 2 * 1024 * 1024)
                .and_then(|t| serde_json::from_str::<SystemSnapshot>(&t).ok())
                .unwrap_or_else(default_system);
        }
        let st = file_stat(&tray_path);
        if st != tray_stat {
            tray_stat = st;
            tray = read_file_limited(&tray_path, 4 * 1024 * 1024)
                .and_then(|t| serde_json::from_str::<TrayFile>(&t).ok());
        }
        let st = file_stat(&media_path);
        if st != media_stat {
            media_stat = st;
            media = read_file_limited(&media_path, 2 * 1024 * 1024)
                .and_then(|t| serde_json::from_str::<MediaFile>(&t).ok());
        }

        let system_fresh = system.updated_ms > 0
            && (now - system.updated_ms).abs() <= 5000;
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

        thread::sleep(Duration::from_millis(250));
    }
}
