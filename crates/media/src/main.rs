mod mpris;

use mpris::{MediaMonitor, PlaybackStatus};
use meta_shell_common::runtime::{
    ensure_runtime_dir, log, now_ms, write_atomic,
};
use serde::Serialize;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Serialize)]
struct MediaOut {
    version: u32,
    updated_ms: i64,
    available: bool,
    has_media: bool,
    player: String,
    identity: String,
    title: String,
    artists: Vec<String>,
    album: String,
    art_path: Option<String>,
    palette: Vec<String>,
    status: String,
    length_us: i64,
    position_us: i64,
}

fn art_url_to_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let decoded = percent_decode(rest);
    let path = String::from_utf8(decoded).ok()?;
    if path.is_empty() {
        return None;
    }
    Some(PathBuf::from(path))
}

fn percent_decode(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h = hex_val(bytes[i + 1]);
            let l = hex_val(bytes[i + 2]);
            if let (Some(h), Some(l)) = (h, l) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn main() {
    let runtime = ensure_runtime_dir().unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let path = runtime.join("media.json");
    let monitor = MediaMonitor::spawn();
    let shared = monitor.shared();
    shared.set_visible(true);
    let mut last_key = String::new();
    let mut palette_cache: Option<(String, Vec<String>)> = None;
    log("started media monitor");

    loop {
        let (info, _) = shared.snapshot();
        let has_media = info.has_media();
        let art_path = if has_media && !info.art_url.is_empty() {
            art_url_to_path(&info.art_url)
                .filter(|p| p.is_file())
                .map(|p| p.to_string_lossy().into_owned())
        } else {
            None
        };
        let palette = if let Some(path) = art_path.as_deref() {
            match palette_cache.as_ref() {
                Some((p, colors)) if p == path => colors.clone(),
                _ => {
                    let colors = palette_for_path(path);
                    palette_cache = Some((path.to_string(), colors.clone()));
                    colors
                }
            }
        } else {
            Vec::new()
        };
        let status = match info.status {
            PlaybackStatus::Playing => "playing",
            PlaybackStatus::Paused => "paused",
            PlaybackStatus::Stopped => "stopped",
        };
        let pos = if has_media {
            info.current_position_us(Instant::now())
        } else {
            0
        };
        let out = MediaOut {
            version: 1,
            updated_ms: now_ms(),
            available: info.available,
            has_media,
            player: info.player.clone(),
            identity: info.identity.clone(),
            title: info.title.clone(),
            artists: info.artists.clone(),
            album: info.album.clone(),
            art_path,
            palette,
            status: status.to_string(),
            length_us: info.length_us,
            position_us: pos,
        };
        let key = format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            out.available,
            out.has_media,
            out.player,
            out.title,
            out.artists.join("\u{1f}"),
            out.album,
            out.art_path.as_deref().unwrap_or(""),
            out.palette.join(","),
            out.status,
            out.length_us,
            out.position_us / 500_000,
        );
        if key != last_key {
            if let Ok(text) = serde_json::to_string(&out) {
                if let Err(e) = write_atomic(&path, &text) {
                    log(&format!("write media.json failed: {e}"));
                } else {
                    last_key = key;
                }
            }
        }
        thread::sleep(Duration::from_millis(500));
    }
}

fn palette_for_path(path: &str) -> Vec<String> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let Ok(img) = image::load_from_memory(&bytes) else {
        return Vec::new();
    };
    let img = img.to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let pixels = w as usize * h as usize;
    let mut step = ((pixels as f32 / 8192.0).sqrt().ceil() as u32).max(1);
    if step > w.min(h) {
        step = 1;
    }
    let mut counts = vec![0u32; 4096];
    let mut sums = vec![[0u64; 3]; 4096];
    let mut samples = 0u32;
    let mut y = 0;
    while y < h {
        let mut x = 0;
        while x < w {
            let p = img.get_pixel(x, y);
            if p[3] >= 32 {
                let idx = (((p[0] >> 4) as usize) << 8)
                    | (((p[1] >> 4) as usize) << 4)
                    | ((p[2] >> 4) as usize);
                counts[idx] += 1;
                sums[idx][0] += p[0] as u64;
                sums[idx][1] += p[1] as u64;
                sums[idx][2] += p[2] as u64;
                samples += 1;
            }
            x += step;
        }
        y += step;
    }
    if samples == 0 {
        return Vec::new();
    }
    let min_count = ((samples as f32) * 0.0012).max(1.0) as u32;
    let mut bins: Vec<(f32, [f32; 3])> = Vec::new();
    for idx in 0..4096 {
        let c = counts[idx];
        if c == 0 || c < min_count {
            continue;
        }
        let s = sums[idx];
        let inv = 1.0 / (c as f32 * 255.0);
        let col = [
            (s[0] as f32 * inv).clamp(0.0, 1.0),
            (s[1] as f32 * inv).clamp(0.0, 1.0),
            (s[2] as f32 * inv).clamp(0.0, 1.0),
        ];
        let mx = col[0].max(col[1]).max(col[2]);
        let mn = col[0].min(col[1]).min(col[2]);
        let sat = if mx > 0.0001 { (mx - mn) / mx } else { 0.0 };
        let score = (c as f32).sqrt() * (0.20 + sat) * (0.25 + mx);
        bins.push((score, col));
    }
    if bins.is_empty() {
        return Vec::new();
    }
    bins.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let a = bins[0].1;
    let mut best_b: Option<(f32, [f32; 3])> = None;
    for (score, c) in bins.iter().skip(1).take(96) {
        let dist = ((c[0] - a[0]).powi(2) + (c[1] - a[1]).powi(2) + (c[2] - a[2]).powi(2)).sqrt()
            / 1.7320508;
        if dist < 0.12 {
            continue;
        }
        let combined = *score * (0.4 + dist);
        if best_b.map(|(s, _)| combined > s).unwrap_or(true) {
            best_b = Some((combined, *c));
        }
    }
    let b = best_b.map(|(_, c)| c).unwrap_or_else(|| {
        let [r, g, b] = a;
        if r + g + b > 1.5 {
            [r * 0.55, g * 0.55, b * 0.55]
        } else {
            [(r + 0.25).min(1.0), (g + 0.25).min(1.0), (b + 0.25).min(1.0)]
        }
    });
    let hex = |c: [f32; 3]| {
        format!(
            "#{:02x}{:02x}{:02x}",
            (c[0].clamp(0.0, 1.0) * 255.0).round() as u8,
            (c[1].clamp(0.0, 1.0) * 255.0).round() as u8,
            (c[2].clamp(0.0, 1.0) * 255.0).round() as u8
        )
    };
    vec![hex(a), hex(b)]
}
