mod topbars_view;
mod view;

use meta_shell_common::config::{load_config, BackendConfig};
use meta_shell_common::runtime::{
    config_path, ensure_runtime_dir, frontend_config_path, log, now_ms, read_file_limited,
    write_atomic,
};
use meta_shell_system::SystemSampler;
use serde_json::Value;
use std::collections::HashMap;
use std::thread;
use std::time::Duration;
use view::FlagsState;

fn main() {
    let dump = std::env::args().any(|a| a == "--dump");
    if dump {
        let mut sampler = SystemSampler::new();
        let snap = sampler.sample(now_ms(), None);
        println!("{}", serde_json::to_string(&snap).unwrap_or_else(|_| "{}".into()));
        return;
    }
    let runtime = ensure_runtime_dir().unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let output_path = runtime.join("data-system.json");
    let cfg_path = config_path();
    let frontend_path = frontend_config_path();
    let mut backend_cfg = load_config(&cfg_path);
    let mut frontend_cfg: Value = read_file_limited(&frontend_path, 2 * 1024 * 1024)
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);

    let mut sampler = SystemSampler::new();
    let mut snap = sampler.sample(now_ms(), None);
    let mut flags = FlagsState {
        notifications: 0,
        microphone: false,
    };
    let mut last_key = String::new();
    let mut next_sample = now_ms() + backend_cfg.system_poll_ms.max(500) as i64;
    let mut next_flags = now_ms() + 1000;
    let mut next_config = now_ms() + 1000;
    log("started system view data service");

    loop {
        let now = now_ms();
        let mut dirty = false;
        let mut flags_changed = false;
        if now >= next_config {
            backend_cfg = load_config(&cfg_path);
            frontend_cfg = read_file_limited(&frontend_path, 2 * 1024 * 1024)
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or(Value::Null);
            next_config = now + 1000;
            dirty = true;
        }
        if now >= next_sample {
            snap = sampler.sample(now, None);
            next_sample = now + backend_cfg.system_poll_ms.max(500) as i64;
            dirty = true;
        }
        if now >= next_flags {
            let (need_notif, need_mic) = flag_needs(&backend_cfg);
            let count = if need_notif { mako_notification_count() } else { 0 };
            let active = if need_mic { microphone_active() } else { false };
            if count != flags.notifications || active != flags.microphone {
                flags.notifications = count;
                flags.microphone = active;
                flags_changed = true;
            }
            next_flags = now + 1000;
        }
        if dirty || flags_changed {
            let fresh = snap.updated_ms > 0 && (now - snap.updated_ms).abs() <= 5000;
            let mut value = view::build(&frontend_cfg, &backend_cfg, &snap, fresh, &flags, now);
            let key = {
                let mut copy = value.clone();
                if let Some(obj) = copy.as_object_mut() {
                    obj.remove("updated_ms");
                }
                copy.to_string()
            };
            if key != last_key {
                if let Some(obj) = value.as_object_mut() {
                    obj.insert("updated_ms".into(), serde_json::json!(now));
                }
                if let Ok(text) = serde_json::to_string(&value) {
                    if let Err(e) = write_atomic(&output_path, &text) {
                        log(&format!("write data-system.json failed: {e}"));
                    } else {
                        last_key = key;
                    }
                }
            }
        }
        let wait_until = next_sample.min(next_flags).min(next_config);
        let wait = (wait_until - now_ms()).clamp(100, 1000);
        thread::sleep(Duration::from_millis(wait as u64));
    }
}

fn flag_needs(cfg: &BackendConfig) -> (bool, bool) {
    let bc = &cfg.bar_content;
    if !view::vb(bc, "enabled", true) {
        return (false, false);
    }
    let mut flags = false;
    let mut notifications = false;
    for island in ["left", "center", "right"] {
        if let Some(arr) = bc
            .get("items")
            .and_then(|i| i.get(island))
            .and_then(|v| v.as_array())
        {
            for v in arr {
                if let Some(name) = v.as_str() {
                    let base = name.split(':').next().unwrap_or(name);
                    if base == "flags" {
                        flags = true;
                    }
                    if base == "notifications" {
                        notifications = true;
                    }
                }
            }
        }
    }
    (notifications || flags, flags)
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
                if name.to_ascii_lowercase().contains(".monitor") {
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
