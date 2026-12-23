use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackStatus {
    Playing,
    Paused,
    Stopped,
}

impl Default for PlaybackStatus {
    fn default() -> Self {
        Self::Stopped
    }
}

#[derive(Clone, Debug)]
pub struct MediaInfo {
    pub available: bool,
    pub player: String,
    pub identity: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    pub art_url: String,
    pub status: PlaybackStatus,
    pub can_seek: bool,
    pub can_next: bool,
    pub can_prev: bool,
    pub length_us: i64,
    pub position_us: i64,
    pub position_at: Instant,
}

impl Default for MediaInfo {
    fn default() -> Self {
        Self {
            available: false,
            player: String::new(),
            identity: String::new(),
            title: String::new(),
            artists: Vec::new(),
            album: String::new(),
            art_url: String::new(),
            status: PlaybackStatus::Stopped,
            can_seek: false,
            can_next: false,
            can_prev: false,
            length_us: 0,
            position_us: 0,
            position_at: Instant::now(),
        }
    }
}

impl MediaInfo {
    pub fn has_media(&self) -> bool {
        self.available
            && (!self.title.is_empty()
                || !self.artists.is_empty()
                || !self.album.is_empty()
                || !self.art_url.is_empty()
                || self.status != PlaybackStatus::Stopped)
    }

    pub fn is_playing(&self) -> bool {
        self.status == PlaybackStatus::Playing
    }

    /// Interpolated playback position in microseconds, clamped to track length.
    pub fn current_position_us(&self, now: Instant) -> i64 {
        let mut pos = self.position_us;
        if self.is_playing() {
            let elapsed = now.saturating_duration_since(self.position_at);
            pos = pos.saturating_add(elapsed.as_micros().min(i64::MAX as u128) as i64);
        }
        if self.length_us > 0 {
            pos = pos.clamp(0, self.length_us);
        }
        pos.max(0)
    }

    fn same_content(&self, other: &Self) -> bool {
        self.available == other.available
            && self.player == other.player
            && self.identity == other.identity
            && self.title == other.title
            && self.artists == other.artists
            && self.album == other.album
            && self.art_url == other.art_url
            && self.status == other.status
            && self.can_seek == other.can_seek
            && self.can_next == other.can_next
            && self.can_prev == other.can_prev
            && self.length_us == other.length_us
    }
}

struct SharedInner {
    info: MediaInfo,
    version: u64,
    visible: bool,
    stop: bool,
}

#[derive(Clone)]
pub struct MediaShared {
    inner: Arc<(Mutex<SharedInner>, Condvar)>,
}

impl MediaShared {
    pub fn new() -> Self {
        Self {
            inner: Arc::new((
                Mutex::new(SharedInner {
                    info: MediaInfo::default(),
                    version: 0,
                    visible: false,
                    stop: false,
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn snapshot(&self) -> (MediaInfo, u64) {
        let (mu, _) = &*self.inner;
        let g = mu.lock().unwrap();
        (g.info.clone(), g.version)
    }

    pub fn set_visible(&self, visible: bool) {
        let (mu, cv) = &*self.inner;
        let mut g = mu.lock().unwrap();
        if g.visible != visible {
            g.visible = visible;
            cv.notify_all();
        }
    }

    fn wait_for_interval<'a>(&self, guard: std::sync::MutexGuard<'a, SharedInner>) -> (std::sync::MutexGuard<'a, SharedInner>, bool) {
        let (mu, cv) = &*self.inner;
        let _ = mu;
        let visible = guard.visible;
        let interval = if visible { 400 } else { 2500 };
        let (g, _) = cv
            .wait_timeout(guard, Duration::from_millis(interval))
            .unwrap();
        (g, visible)
    }
}

pub struct MediaMonitor {
    shared: MediaShared,
    handle: Option<JoinHandle<()>>,
}

impl MediaMonitor {
    pub fn spawn() -> Self {
        let shared = MediaShared::new();
        let thread_shared = shared.clone();
        let handle = thread::Builder::new()
            .name("mpris-monitor".into())
            .spawn(move || monitor_loop(thread_shared))
            .ok();
        Self { shared, handle }
    }

    pub fn shared(&self) -> MediaShared {
        self.shared.clone()
    }
}

impl Drop for MediaMonitor {
    fn drop(&mut self) {
        let (mu, cv) = &*self.shared.inner;
        {
            let mut g = mu.lock().unwrap();
            g.stop = true;
            cv.notify_all();
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn monitor_loop(shared: MediaShared) {
    let mut conn: Option<Connection> = None;
    loop {
        {
            let (mu, _) = &*shared.inner;
            let g = mu.lock().unwrap();
            if g.stop {
                break;
            }
        }
        if conn.is_none() {
            conn = Connection::session().ok();
        }
        let fetched = conn.as_ref().and_then(fetch_active_player);
        if fetched.is_none() && conn.is_some() {
            // Maybe the bus went away; reconnect on next iteration.
            // Keep a valid connection if only no players exist, but test with a
            // tiny unique-name call.
            let alive = conn
                .as_ref()
                .and_then(|c| {
                    Proxy::new(
                        c,
                        "org.freedesktop.DBus",
                        "/org/freedesktop/DBus",
                        "org.freedesktop.DBus",
                    )
                    .ok()
                })
                .and_then(|p| p.call::<_, _, String>("GetId", &()).ok())
                .is_some();
            if !alive {
                conn = None;
            }
        }
        let new_info = fetched.unwrap_or_default();
        {
            let (mu, _) = &*shared.inner;
            let mut g = mu.lock().unwrap();
            if !new_info.same_content(&g.info) {
                g.info = new_info;
                g.version = g.version.wrapping_add(1);
            } else {
                // Keep the fresh position anchor so progress stays accurate.
                let version = g.version;
                g.info = new_info;
                g.version = version;
            }
        }
        let (mu, _) = &*shared.inner;
        let g = mu.lock().unwrap();
        if g.stop {
            break;
        }
        let (mut g, _was_visible) = shared.wait_for_interval(g);
        if g.stop {
            break;
        }
        // Loop immediately; the wait above throttled us. Visibility changes
        // wake the condvar early so a show gets fresh metadata promptly.
        let _ = &mut g;
    }
}

fn fetch_active_player(conn: &Connection) -> Option<MediaInfo> {
    let dbus = Proxy::new(
        conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    )
    .ok()?;
    let names: Vec<String> = dbus.call("ListNames", &()).ok()?;
    let mut players: Vec<String> = names
        .into_iter()
        .filter(|n| n.starts_with("org.mpris.MediaPlayer2."))
        .collect();
    players.sort();
    let mut candidates: Vec<MediaInfo> = Vec::new();
    for name in players {
        if let Some(info) = fetch_player(conn, &name) {
            candidates.push(info);
        }
    }
    if candidates.is_empty() {
        return None;
    }
    candidates
        .iter()
        .filter(|c| c.status == PlaybackStatus::Playing)
        .cloned()
        .next()
        .or_else(|| {
            candidates
                .iter()
                .filter(|c| c.status == PlaybackStatus::Paused)
                .cloned()
                .next()
        })
        .or_else(|| candidates.first().cloned())
}

fn fetch_player(conn: &Connection, name: &str) -> Option<MediaInfo> {
    let player = Proxy::new(
        conn,
        name,
        "/org/mpris/MediaPlayer2",
        "org.mpris.MediaPlayer2.Player",
    )
    .ok()?;
    let root = Proxy::new(
        conn,
        name,
        "/org/mpris/MediaPlayer2",
        "org.mpris.MediaPlayer2",
    )
    .ok();
    let identity = root
        .and_then(|p| p.get_property::<String>("Identity").ok())
        .unwrap_or_default();
    let status_str: String = player
        .get_property("PlaybackStatus")
        .unwrap_or_else(|_| "Stopped".into());
    let status = match status_str.as_str() {
        "Playing" => PlaybackStatus::Playing,
        "Paused" => PlaybackStatus::Paused,
        _ => PlaybackStatus::Stopped,
    };
    let mut info = MediaInfo {
        available: true,
        player: name.to_string(),
        identity,
        status,
        ..MediaInfo::default()
    };
    if let Ok(meta) = player.get_property::<HashMap<String, OwnedValue>>("Metadata") {
        if let Some(v) = meta.get("xesam:title") {
            info.title = value_to_string(v).unwrap_or_default();
        }
        if let Some(v) = meta.get("xesam:artist") {
            info.artists = value_to_strings(v);
        }
        if let Some(v) = meta.get("xesam:album") {
            info.album = value_to_string(v).unwrap_or_default();
        }
        if let Some(v) = meta.get("mpris:length") {
            info.length_us = value_to_i64(v).unwrap_or(0);
        }
        if let Some(v) = meta.get("mpris:artUrl") {
            info.art_url = value_to_string(v).unwrap_or_default();
        }
    }
    info.can_seek = player.get_property::<bool>("CanSeek").unwrap_or(false);
    info.can_next = player.get_property::<bool>("CanGoNext").unwrap_or(false);
    info.can_prev = player.get_property::<bool>("CanGoPrevious").unwrap_or(false);
    if let Ok(pos) = player.get_property::<i64>("Position") {
        info.position_us = pos.max(0);
    } else if let Ok(pos) = player.get_property::<u64>("Position") {
        info.position_us = pos.min(i64::MAX as u64) as i64;
    }
    info.position_at = Instant::now();
    Some(info)
}

fn value_to_string(v: &OwnedValue) -> Option<String> {
    match &**v {
        Value::Str(s) => Some(s.to_string()),
        Value::ObjectPath(p) => Some(p.to_string()),
        Value::Signature(s) => Some(s.to_string()),
        _ => None,
    }
}

fn value_to_strings(v: &OwnedValue) -> Vec<String> {
    match &**v {
        Value::Str(s) => vec![s.to_string()],
        Value::Array(arr) => arr
            .inner()
            .iter()
            .filter_map(|item| match item {
                Value::Str(s) => Some(s.to_string()),
                Value::ObjectPath(p) => Some(p.to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn value_to_i64(v: &OwnedValue) -> Option<i64> {
    match &**v {
        Value::I64(n) => Some(*n),
        Value::U64(n) => Some((*n).min(i64::MAX as u64) as i64),
        Value::I32(n) => Some(*n as i64),
        Value::U32(n) => Some(*n as i64),
        Value::I16(n) => Some(*n as i64),
        Value::U16(n) => Some(*n as i64),
        Value::U8(n) => Some(*n as i64),
        _ => None,
    }
}
