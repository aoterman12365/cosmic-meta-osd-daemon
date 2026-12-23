mod top_bars;

use meta_shell_common::config::load_config;
use meta_shell_common::runtime::{
    config_path, ensure_runtime_dir, file_stat, log, now_ms, read_file_limited, FileStat,
};
use meta_shell_system::SystemSnapshot;
use std::thread;
use std::time::Duration;
use top_bars::TopBars;

fn main() {
    let runtime = ensure_runtime_dir().unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let cfg_path = config_path();
    let system_path = runtime.join("system.json");
    let out_path = runtime.join("top-bars.json");

    let mut cfg_stat: Option<FileStat> = None;
    let mut sys_stat: Option<FileStat> = None;
    let mut top_bars = TopBars::new();
    let mut last_system: Option<SystemSnapshot> = None;

    loop {
        let mut changed = false;
        let st = file_stat(&cfg_path);
        if st != cfg_stat {
            cfg_stat = st;
            let cfg = load_config(&cfg_path);
            top_bars.configure(cfg.top_bars);
            changed = true;
            log("loaded top-bars config");
        }
        let sst = file_stat(&system_path);
        if sst != sys_stat {
            sys_stat = sst;
            if let Some(text) = read_file_limited(&system_path, 2 * 1024 * 1024) {
                if let Ok(sys) = serde_json::from_str::<SystemSnapshot>(&text) {
                    last_system = Some(sys);
                    changed = true;
                }
            }
        }
        if changed {
            if let Some(sys) = last_system.as_ref() {
                write_bars(&mut top_bars, &out_path, sys);
            }
        }
        thread::sleep(Duration::from_millis(200));
    }
}

fn write_bars(top_bars: &mut TopBars, out_path: &std::path::Path, sys: &SystemSnapshot) {
    if let Err(e) = top_bars.write_if_changed(out_path, sys, now_ms()) {
        log(&format!("write top-bars.json failed: {e}"));
    }
}
