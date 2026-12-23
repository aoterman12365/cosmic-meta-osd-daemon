#![recursion_limit = "256"]

mod cava;
mod mpris;

use cava::CavaProcess;
use meta_shell_common::config::{config_path, load_config};
use meta_shell_common::runtime::{ensure_runtime_dir, log, now_ms, write_atomic};
use mpris::{MediaMonitor, PlaybackStatus};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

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

fn cache_cover_bytes(bytes: &[u8], runtime: &Path) -> Option<String> {
    if bytes.is_empty() || bytes.len() > 16 * 1024 * 1024 {
        return None;
    }
    let mut hash = 1469598103934665603u64;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(1099511628211);
    }
    let dir = runtime.join("covers");
    std::fs::create_dir_all(&dir).ok()?;
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    let dest = dir.join(format!("cover-{hash:016x}.png"));
    if !dest.is_file() {
        let tmp = dir.join(format!(".tmp-cover-{}-{:016x}", std::process::id(), hash));
        std::fs::write(&tmp, bytes).ok()?;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        if std::fs::rename(&tmp, &dest).is_err() {
            let _ = std::fs::remove_file(&tmp);
            if !dest.is_file() {
                return None;
            }
        }
    }
    Some(dest.to_string_lossy().into_owned())
}

fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u32;
    for b in text.bytes() {
        if b == b'=' || b.is_ascii_whitespace() {
            continue;
        }
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

fn cover_from_data_url(url: &str, runtime: &Path) -> Option<String> {
    let rest = url.strip_prefix("data:")?;
    let (header, payload) = rest.split_once(',')?;
    let bytes = if header.to_ascii_lowercase().contains(";base64") {
        decode_base64(payload)?
    } else {
        // Percent-encoded inline data URL.
        percent_decode(payload)
    };
    cache_cover_bytes(&bytes, runtime)
}

fn cover_from_http(url: &str, runtime: &Path) -> Option<String> {
    let tmp = runtime.join(format!(".cover-download-{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let status = std::process::Command::new("curl")
        .args(["-fsSL", "--max-time", "6", "--max-filesize", "16777216", "-o"])
        .arg(&tmp)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    let result = matches!(status, Ok(s) if s.success())
        .then(|| std::fs::read(&tmp).ok())
        .flatten()
        .and_then(|bytes| cache_cover_bytes(&bytes, runtime));
    let _ = std::fs::remove_file(&tmp);
    result
}

fn resolve_cover(url: &str, runtime: &Path) -> Option<String> {
    if let Some(path) = art_url_to_path(url) {
        if !path.is_file() {
            return None;
        }
        let bytes = std::fs::read(&path).ok()?;
        return cache_cover_bytes(&bytes, runtime);
    }
    if url.starts_with("data:") {
        return cover_from_data_url(url, runtime);
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        return cover_from_http(url, runtime);
    }
    None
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

fn main() {
    let runtime = ensure_runtime_dir().unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let path = runtime.join("data-media.json");
    let monitor = MediaMonitor::spawn();
    let shared = monitor.shared();
    shared.set_visible(true);
    let backend_cfg = load_config(&config_path());
    let cava_cfg = backend_cfg.cava;
    let bars = cava_cfg.bars;
    let mut cava: Option<CavaProcess> = None;
    let mut displayed = vec![0.0f32; bars];
    let mut cava_retry_at = Instant::now();
    let mut last_key = String::new();
    let mut cover_cache: Option<(String, Option<String>, Vec<String>)> = None;
    log("started media data service");

    loop {
        let (info, _) = shared.snapshot();
        let has_media = info.has_media();
        let (art_path, palette) = if has_media && !info.art_url.is_empty() {
            let cached = cover_cache
                .as_ref()
                .filter(|(url, _, _)| url == &info.art_url);
            if let Some((_, path, colors)) = cached {
                (path.clone(), colors.clone())
            } else {
                let path = resolve_cover(&info.art_url, &runtime);
                let colors = path
                    .as_deref()
                    .map(palette_for_path)
                    .unwrap_or_default();
                cover_cache = Some((info.art_url.clone(), path.clone(), colors.clone()));
                (path, colors)
            }
        } else {
            cover_cache = None;
            (None, Vec::new())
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
        let progress = if has_media && info.length_us > 0 {
            (pos as f32 / info.length_us as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let playing = status == "playing";
        let want_cava = has_media && playing && cava_cfg.enabled;
        if want_cava {
            if cava.is_none() && Instant::now() >= cava_retry_at {
                cava = CavaProcess::spawn(&cava_cfg, &runtime, bars);
                if cava.is_none() {
                    cava_retry_at = Instant::now() + Duration::from_secs(3);
                }
            }
            if let Some(process) = cava.as_mut() {
                if !process.is_running() {
                    cava = None;
                    displayed.fill(0.0);
                    cava_retry_at = Instant::now() + Duration::from_secs(2);
                }
            }
        } else {
            cava = None;
            displayed.fill(0.0);
        }

        let target = cava
            .as_ref()
            .map(|process| process.latest())
            .unwrap_or_else(|| vec![0.0; bars]);
        for (i, slot) in displayed.iter_mut().enumerate() {
            let goal = target.get(i).copied().unwrap_or(0.0).clamp(0.0, 1.0);
            // Fast attack, slower decay; values are already normalized 0..1.
            let factor = if goal > *slot { 0.62 } else { 0.16 };
            *slot += (goal - *slot) * factor;
            if *slot < 0.003 {
                *slot = 0.0;
            }
        }
        let visualizer: Vec<f32> = if has_media {
            displayed
                .iter()
                .map(|v| (v * 1000.0).round() / 1000.0)
                .collect()
        } else {
            Vec::new()
        };
        let view = json!({
            "version": 1,
            "updated_ms": now_ms(),
            "has_media": has_media,
            "title": if has_media { info.title.as_str() } else { "" },
            "artist": info.artists.join(", "),
            "album": info.album,
            "status": status,
            "art_path": art_path,
            "has_cover": has_media && art_path.is_some(),
            "palette": palette,
            "progress": progress,
            "visualizer": visualizer,
        });
        let mut key_value = view.clone();
        if let Some(obj) = key_value.as_object_mut() {
            obj.remove("updated_ms");
            if let Some(p) = obj.get("progress").and_then(|v| v.as_f64()) {
                obj.insert("progress".into(), json!((p * 200.0).round() / 200.0));
            }
        }
        let key = key_value.to_string();
        if key != last_key {
            if let Ok(text) = serde_json::to_string(&view) {
                if let Err(e) = write_atomic(&path, &text) {
                    log(&format!("write data-media.json failed: {e}"));
                } else {
                    last_key = key;
                }
            }
        }
        let interval = if has_media && playing { 33 } else { 500 };
        thread::sleep(Duration::from_millis(interval));
    }
}
