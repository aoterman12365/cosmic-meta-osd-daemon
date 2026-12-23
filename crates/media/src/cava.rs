use meta_shell_common::config::CavaConfig;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

pub struct CavaProcess {
    child: Child,
    reader: Option<JoinHandle<()>>,
    levels: Arc<Mutex<Vec<f32>>>,
    config_path: PathBuf,
}

impl CavaProcess {
    pub fn spawn(cfg: &CavaConfig, runtime_dir: &Path, bars: usize) -> Option<Self> {
        let config_path = runtime_dir.join(format!("cava-{}.conf", std::process::id()));
        let config = format!(
            "[general]\n\
             framerate = {}\n\
             bars = {}\n\
             sensitivity = {}\n\
             \n\
             [input]\n\
             method = {}\n\
             source = {}\n\
             \n\
             [output]\n\
             method = raw\n\
             raw_target = /dev/stdout\n\
             data_format = ascii\n\
             ascii_max_range = 1000\n\
             bar_delimiter = 59\n\
             frame_delimiter = 10\n",
            cfg.framerate.clamp(10, 60),
            bars.clamp(1, 32),
            cfg.sensitivity.clamp(1, 300),
            cfg.input_method,
            cfg.input_source,
        );
        if let Err(e) = fs::write(&config_path, config) {
            eprintln!("meta-shell-media: write cava config failed: {e}");
            return None;
        }
        let _ = fs::set_permissions(&config_path, fs::Permissions::from_mode(0o600));
        let mut child = match Command::new(&cfg.cava_path)
            .arg("-p")
            .arg(&config_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(e) => {
                eprintln!("meta-shell-media: spawn {} failed: {e}", cfg.cava_path);
                let _ = fs::remove_file(&config_path);
                return None;
            }
        };
        let stdout = child.stdout.take()?;
        let levels = Arc::new(Mutex::new(vec![0.0f32; bars]));
        let shared = levels.clone();
        let reader = thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                let Ok(line) = line else {
                    break;
                };
                if let Some(frame) = parse_frame(&line, bars) {
                    if let Ok(mut guard) = shared.lock() {
                        *guard = frame;
                    }
                }
            }
        });
        Some(Self {
            child,
            reader: Some(reader),
            levels,
            config_path,
        })
    }

    pub fn latest(&self) -> Vec<f32> {
        self.levels
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for CavaProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        let _ = fs::remove_file(&self.config_path);
    }
}

fn parse_frame(line: &str, bars: usize) -> Option<Vec<f32>> {
    let mut frame = Vec::with_capacity(bars);
    for part in line.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Ok(value) = part.parse::<f32>() else {
            continue;
        };
        frame.push((value / 1000.0).clamp(0.0, 1.0));
        if frame.len() == bars {
            return Some(frame);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_frame_normalizes_and_requires_bar_count() {
        let frame = parse_frame("0;250;500;1000;\n", 4).unwrap();
        assert_eq!(frame, vec![0.0, 0.25, 0.5, 1.0]);
        assert!(parse_frame("0;250;500;\n", 4).is_none());
    }
}
