use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub fn verbose() -> bool {
    std::env::args().any(|a| a == "-v" || a == "--verbose")
}

pub fn log(msg: &str) {
    if verbose() {
        eprintln!("meta-shell: {msg}");
    }
}

pub fn now_ms() -> i64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe {
        libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts);
    }
    ts.tv_sec * 1000 + ts.tv_nsec / 1_000_000
}

pub fn now_ms_u64() -> u64 {
    now_ms() as u64
}

pub fn runtime_dir() -> PathBuf {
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

pub fn frontend_config_path() -> PathBuf {
    if let Ok(p) = std::env::var("META_SHELL_CONFIG") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("meta-shell/config.json");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config/meta-shell/config.json");
    }
    PathBuf::from("/tmp/meta-shell/config.json")
}

pub fn config_path() -> PathBuf {
    if let Ok(p) = std::env::var("META_SHELL_BACKEND_CONFIG") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("meta-shell/backend.json");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".config/meta-shell/backend.json");
    }
    PathBuf::from("/tmp/meta-shell/backend.json")
}

pub fn ensure_runtime_dir() -> Result<PathBuf, String> {
    let dir = runtime_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    set_mode(&dir, 0o700);
    Ok(dir)
}

pub fn set_mode(path: &Path, mode: u32) {
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
}

pub fn write_atomic(path: &Path, data: &str) -> std::io::Result<()> {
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

pub fn read_file_limited(path: &Path, max_bytes: u64) -> Option<String> {
    let md = fs::metadata(path).ok()?;
    if !md.is_file() || md.len() > max_bytes {
        return None;
    }
    fs::read_to_string(path).ok()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct FileStat {
    pub ino: u64,
    pub size: u64,
    pub mtime: i64,
    pub mtime_ns: i64,
}

pub fn file_stat(path: &Path) -> Option<FileStat> {
    use std::os::unix::fs::MetadataExt;
    let md = fs::metadata(path).ok()?;
    Some(FileStat {
        ino: md.ino(),
        size: md.size(),
        mtime: md.mtime(),
        mtime_ns: md.mtime_nsec(),
    })
}
