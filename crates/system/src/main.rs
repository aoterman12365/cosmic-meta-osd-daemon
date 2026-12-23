use meta_shell_common::config::load_config;
use meta_shell_common::runtime::{
    config_path, ensure_runtime_dir, file_stat, log, now_ms, write_atomic, FileStat,
};
use meta_shell_system::SystemSampler;
use std::thread;
use std::time::Duration;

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
    let system_path = runtime.join("system.json");
    let cfg_path = config_path();
    let mut cfg_stat: Option<FileStat> = None;
    let mut next_poll = now_ms();
    let mut sampler = SystemSampler::new();

    loop {
        let now = now_ms();
        let st = file_stat(&cfg_path);
        if st != cfg_stat {
            cfg_stat = st;
            let cfg = load_config(&cfg_path);
            log(&format!(
                "system config: poll_ms={}",
                cfg.system_poll_ms
            ));
        }
        if now >= next_poll {
            let cfg = load_config(&cfg_path);
            let snap = sampler.sample(now, None);
            match serde_json::to_string(&snap) {
                Ok(text) => {
                    if let Err(e) = write_atomic(&system_path, &text) {
                        log(&format!("write system.json failed: {e}"));
                    }
                }
                Err(e) => log(&format!("serialize system snapshot failed: {e}")),
            }
            next_poll = now + (cfg.system_poll_ms as i64).max(500);
        }
        let wait = (next_poll - now_ms()).clamp(50, 1000);
        thread::sleep(Duration::from_millis(wait as u64));
    }
}
