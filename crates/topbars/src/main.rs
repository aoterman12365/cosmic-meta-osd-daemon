mod top_bars;

use meta_shell_common::config::load_config;
use meta_shell_common::runtime::{
    config_path, ensure_runtime_dir, log, now_ms, read_file_limited,
};
use meta_shell_common::watch::DirWatcher;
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
    let cfg_name = cfg_path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "backend.json".into());

    let mut cfg = load_config(&cfg_path);
    let mut top_bars = TopBars::new();
    top_bars.configure(cfg.top_bars.clone());
    let mut last_system = read_file_limited(&system_path, 2 * 1024 * 1024)
        .and_then(|t| serde_json::from_str::<SystemSnapshot>(&t).ok());
    let mut watcher = DirWatcher::new(&[
        runtime.clone(),
        cfg_path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| runtime.clone()),
    ]);

    if let Some(sys) = last_system.as_ref() {
        write_bars(&mut top_bars, &out_path, sys);
    }
    log("started top-bars generator");

    loop {
        let mut changed = false;
        if let Some(w) = watcher.as_mut() {
            let mut pfd = libc::pollfd {
                fd: w.fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let ret = unsafe { libc::poll(&mut pfd, 1, 2000) };
            if ret > 0 && pfd.revents & libc::POLLIN != 0 {
                let names = w.drain();
                let all = names.iter().any(|n| n == "*");
                if names.iter().any(|n| n == "system.json") || all {
                    last_system = read_file_limited(&system_path, 2 * 1024 * 1024)
                        .and_then(|t| serde_json::from_str::<SystemSnapshot>(&t).ok());
                    changed = true;
                }
                if names.iter().any(|n| n == &cfg_name) || all {
                    cfg = load_config(&cfg_path);
                    top_bars.configure(cfg.top_bars.clone());
                    changed = true;
                    log("loaded top-bars config");
                }
            }
        } else {
            thread::sleep(Duration::from_millis(250));
            // Fallback path if inotify is unavailable.
            cfg = load_config(&cfg_path);
            top_bars.configure(cfg.top_bars.clone());
            last_system = read_file_limited(&system_path, 2 * 1024 * 1024)
                .and_then(|t| serde_json::from_str::<SystemSnapshot>(&t).ok());
            changed = true;
        }
        if changed {
            if let Some(sys) = last_system.as_ref() {
                write_bars(&mut top_bars, &out_path, sys);
            }
        }
    }
}

fn write_bars(top_bars: &mut TopBars, out_path: &std::path::Path, sys: &SystemSnapshot) {
    if let Err(e) = top_bars.write_if_changed(out_path, sys, now_ms()) {
        log(&format!("write top-bars.json failed: {e}"));
    }
}
