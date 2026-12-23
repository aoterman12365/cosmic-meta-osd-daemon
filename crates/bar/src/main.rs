mod bar;
mod ui;

use bar::BarContent;
use meta_shell_common::config::load_config;
use meta_shell_common::runtime::{
    config_path, ensure_runtime_dir, file_stat, log, now_ms, read_file_limited, write_atomic,
};
use meta_shell_common::state::Snapshot;
use meta_shell_system::SystemSnapshot;
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::thread;
use std::time::Duration;

fn setup_control(runtime: &Path) -> Option<UnixListener> {
    let path = runtime.join("bar.sock");
    let _ = fs::remove_file(&path);
    match UnixListener::bind(&path) {
        Ok(listener) => {
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
            if let Err(e) = listener.set_nonblocking(true) {
                log(&format!("bar control nonblocking failed: {e}"));
            }
            Some(listener)
        }
        Err(e) => {
            log(&format!("bar control socket failed: {e}"));
            None
        }
    }
}

fn process_control(listener: &UnixListener, bc: &mut BarContent, cfg: &Value) -> bool {
    let mut changed = false;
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
                        if line.is_empty() {
                            continue;
                        }
                        let Ok(v) = serde_json::from_str::<Value>(line) else {
                            log(&format!("bar control: invalid json: {line}"));
                            continue;
                        };
                        if v.get("action").and_then(|x| x.as_str()) == Some("trigger_alert") {
                            let widget = v
                                .get("widget")
                                .or_else(|| v.get("name"))
                                .and_then(|x| x.as_str())
                                .unwrap_or("");
                            if bc.trigger(cfg, widget) {
                                log(&format!("bar control: trigger alert widget={widget}"));
                                changed = true;
                            }
                        } else {
                            log(&format!("bar control: unknown action {line}"));
                        }
                    }
                }
                let _ = stream.write_all(b"ok\n");
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(_) => break,
        }
    }
    changed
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
    let mut source_names: HashMap<i64, String> = HashMap::new();
    if sources_out.status.success() {
        for line in String::from_utf8_lossy(&sources_out.stdout).lines() {
            let mut it = line.split_whitespace();
            let Some(idx) = it.next().and_then(|s| s.parse::<i64>().ok()) else {
                continue;
            };
            let Some(name) = it.next() else { continue };
            source_names.insert(idx, name.to_string());
        }
    }
    parse_source_outputs_active(&String::from_utf8_lossy(&out.stdout), &source_names)
}

fn parse_source_outputs_active(text: &str, source_names: &HashMap<i64, String>) -> bool {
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
                if lower.contains(".monitor") {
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
    serde_json::from_slice::<Vec<Value>>(&out.stdout)
        .map(|v| v.len() as u32)
        .unwrap_or(0)
}

fn main() {
    let runtime = ensure_runtime_dir().unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let cfg_path = config_path();
    let state_path = runtime.join("state.json");
    let system_path = runtime.join("system.json");
    let ui_path = runtime.join("bar-ui.json");
    let control = setup_control(&runtime);

    let mut config = load_config(&cfg_path);
    let mut bar_cfg: Value = config.bar_content.clone();
    let mut snapshot = Snapshot::default();
    let mut system: Option<SystemSnapshot> = None;
    let mut bc = BarContent::new();
    let mut seq: i64 = 0;
    let mut last_key = String::new();
    let mut next_tick = 0i64;
    let mut notifications_check_at = 0i64;
    let mut microphone_check_at = 0i64;

    // Initial load.
    let mut cfg_stat = file_stat(&cfg_path);
    if let Some(text) = read_file_limited(&state_path, 4 * 1024 * 1024) {
        if let Ok(v) = serde_json::from_str::<Snapshot>(&text) {
            snapshot = v;
        }
    }
    if let Some(text) = read_file_limited(&system_path, 2 * 1024 * 1024) {
        if let Ok(v) = serde_json::from_str::<SystemSnapshot>(&text) {
            system = Some(v);
        }
    }
    let mut state_stat = file_stat(&state_path);
    let mut system_stat = file_stat(&system_path);
    log("started bar generator");

    loop {
        let now = now_ms();
        let mut changed = false;

        let st = file_stat(&cfg_path);
        if st != cfg_stat {
            cfg_stat = st;
            config = load_config(&cfg_path);
            bar_cfg = config.bar_content.clone();
            notifications_check_at = 0;
            microphone_check_at = 0;
            changed = true;
            log("reloaded bar config");
        }

        let st = file_stat(&state_path);
        if st != state_stat {
            state_stat = st;
            if let Some(text) = read_file_limited(&state_path, 4 * 1024 * 1024) {
                if let Ok(v) = serde_json::from_str::<Snapshot>(&text) {
                    snapshot = v;
                    changed = true;
                }
            }
        }

        let st = file_stat(&system_path);
        if st != system_stat {
            system_stat = st;
            if let Some(text) = read_file_limited(&system_path, 2 * 1024 * 1024) {
                if let Ok(v) = serde_json::from_str::<SystemSnapshot>(&text) {
                    system = Some(v);
                    changed = true;
                }
            }
        }

        if let Some(listener) = &control {
            if process_control(listener, &mut bc, &bar_cfg) {
                changed = true;
            }
        }

        if now >= notifications_check_at {
            let count = if BarContent::needs_notifications(&bar_cfg) {
                mako_notification_count()
            } else {
                0
            };
            if bc.set_notifications_count(count) {
                changed = true;
            }
            notifications_check_at = now + 1000;
        }
        if now >= microphone_check_at {
            let active = if BarContent::needs_microphone(&bar_cfg) {
                microphone_active()
            } else {
                false
            };
            if bc.set_microphone_active(active) {
                changed = true;
            }
            microphone_check_at = now + 1000;
        }

        if let Some(sys) = system.as_ref() {
            if changed || now >= next_tick {
                let items = bc.collect(&bar_cfg, sys, &snapshot, now);
                let (key, text) = ui::build_file(&items, seq + 1, now);
                if key != last_key {
                    seq += 1;
                    if let Err(e) = write_atomic(&ui_path, &text) {
                        log(&format!("write bar-ui.json failed: {e}"));
                    } else {
                        last_key = key;
                    }
                }
                next_tick = now + 1000;
            }
        }

        thread::sleep(Duration::from_millis(250));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn microphone_parser_ignores_monitor_and_corked() {
        let map = HashMap::from([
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
}
