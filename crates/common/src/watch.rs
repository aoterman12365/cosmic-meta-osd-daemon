use std::ffi::CString;
use std::os::fd::RawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

/// Small inotify wrapper for watching one or more directories.
/// `drain()` returns changed file names; `"*"` means the caller should
/// rescan everything (queue overflow or directory moved/removed).
pub struct DirWatcher {
    fd: RawFd,
    watches: Vec<(i32, PathBuf)>,
}

impl DirWatcher {
    pub fn new(dirs: &[PathBuf]) -> Option<Self> {
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return None;
        }
        let mask = libc::IN_MOVED_TO
            | libc::IN_CLOSE_WRITE
            | libc::IN_CREATE
            | libc::IN_DELETE
            | libc::IN_DELETE_SELF
            | libc::IN_MOVE_SELF;
        let mut watches = Vec::new();
        for dir in dirs {
            if let Ok(cpath) = CString::new(dir.as_os_str().as_bytes()) {
                let wd = unsafe { libc::inotify_add_watch(fd, cpath.as_ptr(), mask) };
                if wd >= 0 {
                    watches.push((wd, dir.clone()));
                }
            }
        }
        if watches.is_empty() {
            unsafe { libc::close(fd) };
            return None;
        }
        Some(Self { fd, watches })
    }

    pub fn fd(&self) -> RawFd {
        self.fd
    }

    pub fn drain(&mut self) -> Vec<String> {
        let mut names = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let n = unsafe {
                libc::read(
                    self.fd,
                    buf.as_mut_ptr() as *mut libc::c_void,
                    buf.len(),
                )
            };
            if n <= 0 {
                break;
            }
            let n = n as usize;
            let mut off = 0usize;
            while off + std::mem::size_of::<libc::inotify_event>() <= n {
                let ev = unsafe {
                    std::ptr::read_unaligned(buf.as_ptr().add(off) as *const libc::inotify_event)
                };
                let rec_len = std::mem::size_of::<libc::inotify_event>() + ev.len as usize;
                off += rec_len;
                if ev.mask & libc::IN_Q_OVERFLOW != 0 {
                    names.clear();
                    names.push("*".into());
                    return names;
                }
                if ev.mask & (libc::IN_DELETE_SELF | libc::IN_MOVE_SELF | libc::IN_IGNORED) != 0 {
                    self.watches.retain(|(wd, _)| *wd != ev.wd);
                    names.clear();
                    names.push("*".into());
                    return names;
                }
                if ev.len == 0 {
                    continue;
                }
                let name_ptr = unsafe { buf.as_ptr().add(off - ev.len as usize) };
                let name_bytes =
                    unsafe { std::slice::from_raw_parts(name_ptr, ev.len as usize) };
                let name_bytes =
                    &name_bytes[..name_bytes.iter().position(|b| *b == 0).unwrap_or(name_bytes.len())];
                if let Ok(name) = std::str::from_utf8(name_bytes) {
                    if !name.is_empty() {
                        names.push(name.to_string());
                    }
                }
            }
        }
        names
    }
}

impl Drop for DirWatcher {
    fn drop(&mut self) {
        unsafe { libc::close(self.fd) };
    }
}
