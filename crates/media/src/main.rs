#![recursion_limit = "256"]

mod mpris;

use mpris::{MediaMonitor, PlaybackStatus};
use meta_shell_common::color::Color;
use meta_shell_common::runtime::{
    ensure_runtime_dir, frontend_config_path, log, now_ms, read_file_limited, write_atomic,
};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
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
    let cfg_path = frontend_config_path();
    let monitor = MediaMonitor::spawn();
    let shared = monitor.shared();
    shared.set_visible(true);
    let mut last_key = String::new();
    let mut palette_cache: Option<(String, Vec<String>)> = None;
    log("started media view service");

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
        let frontend_cfg: Value = read_file_limited(&cfg_path, 2 * 1024 * 1024)
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        let view = build_view(
            has_media,
            &info.title,
            &info.artists.join(", "),
            &info.album,
            &status,
            art_path.as_deref(),
            &palette,
            info.length_us,
            pos,
            &frontend_cfg,
            now_ms(),
        );
        let mut key_value = view.clone();
        if let Some(obj) = key_value.as_object_mut() {
            obj.remove("updated_ms");
        }
        // Progress updates are quantized to half-second buckets.
        if let Some(obj) = key_value.as_object_mut() {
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
        thread::sleep(Duration::from_millis(500));
    }
}

#[allow(clippy::too_many_arguments)]
fn build_view(
    has_media: bool,
    title: &str,
    artist: &str,
    album: &str,
    status: &str,
    art_path: Option<&str>,
    palette: &[String],
    length_us: i64,
    position_us: i64,
    frontend_cfg: &Value,
    now_ms: i64,
) -> Value {
    let ui = vf(frontend_cfg, "ui_scale", 1.0);
    let font_family = vs(Some(frontend_cfg), "font_family", "Sans");
    let colors = frontend_cfg.get("colors").cloned().unwrap_or(Value::Null);
    let w = frontend_cfg
        .get("widgets")
        .and_then(|v| v.get("media"))
        .cloned()
        .unwrap_or(Value::Null);
    let px = |v: f32| v * ui;
    let clock = w.get("clock");
    let vis = w.get("visualizer");
    let vcfg = vis.unwrap_or(&Value::Null);

    let show_clock = vb(&w, "show_clock", true);
    let show_cover = vb(&w, "show_cover", true);
    let cfg_show_title = vb(&w, "show_title", true);
    let cfg_show_artist = vb(&w, "show_artist", true);
    let cfg_show_album = vb(&w, "show_album", false);
    let cfg_show_progress = vb(&w, "show_progress", true);
    let cfg_show_status = vb(&w, "show_status", true);
    let show_when_no_media = vb(&w, "show_when_no_media", true);
    let no_media_mode = vs(Some(&w), "no_media_mode", "clock");
    if !has_media && (!show_when_no_media || no_media_mode == "hide") {
        return json!({ "version": 1, "updated_ms": now_ms, "visible": false });
    }
    let placeholder_title = vs(Some(&w), "placeholder_title", "");
    let placeholder_artist = vs(Some(&w), "placeholder_artist", "");
    let title = if has_media { title.to_string() } else { placeholder_title.clone() };
    let artist = if has_media { artist.to_string() } else { placeholder_artist.clone() };
    let album = if has_media { album.to_string() } else { String::new() };
    let show_title = (has_media || !placeholder_title.is_empty()) && cfg_show_title && !title.is_empty();
    let show_artist = (has_media || !placeholder_artist.is_empty()) && cfg_show_artist && !artist.is_empty();
    let show_album = has_media && cfg_show_album && !album.is_empty();
    let text_enabled = show_title || show_artist || show_album || (has_media && cfg_show_progress) || (has_media && cfg_show_status);
    let vis_enabled = vb(vcfg, "enabled", vb(&w, "show_visualizer", true));
    let vis_reserved = has_media && vis_enabled;
    let compact = if text_enabled || vis_reserved {
        false
    } else if !has_media && no_media_mode != "clock" {
        false
    } else {
        true
    };

    let width = px(vf(&w, "width", 270.0)).max(60.0);
    let pad_x = px(vf(&w, "padding_x", 10.0));
    let pad_y = px(vf(&w, "padding_y", 8.0));
    let gap = px(vf(&w, "gap", 10.0));
    let clock_d = px(vf(&w, "clock_size", 48.0)).clamp(16.0, 512.0);
    let cover_radius = px(vf(&w, "cover_radius", 10.0)).min(clock_d * 0.5);
    let row_gap = px(vf(&w, "row_gap", 4.0));
    let title_px = px(vf(&w, "title_font_size", 13.5));
    let artist_px = px(vf(&w, "artist_font_size", 11.5));
    let album_px = px(vf(&w, "album_font_size", 10.5));
    let progress_h = px(vf(&w, "progress_height", 3.0)).clamp(1.0, 32.0);
    let status_size = px(9.0);
    let vis_w = px(vf(vcfg, "width", 48.0));
    let vis_h = px(vf(vcfg, "height", 36.0)).min(clock_d);
    let vis_bars = vi(vcfg, "bars", 12).clamp(1, 64) as usize;
    let vis_gap = px(vf(vcfg, "gap", 2.0));
    let vis_color = opt_color(vcfg, "color")
        .unwrap_or_else(|| cfg_color(&colors, "pill_active", Color::new(0.63, 0.75, 0.92, 1.0)));

    let (panel_w, text_w) = if compact {
        (clock_d + 2.0 * pad_x, 0.0)
    } else if !text_enabled {
        let mut ww = clock_d + 2.0 * pad_x;
        if vis_reserved {
            ww += gap + vis_w;
        }
        (ww, 0.0)
    } else {
        let ww = width.max(clock_d + 2.0 * pad_x);
        let mut tw = ww - 2.0 * pad_x - clock_d - gap;
        if vis_reserved {
            tw -= gap + vis_w;
        }
        (ww, tw.max(1.0))
    };

    let pill = cfg_color(&colors, "pill", Color::new(1.0, 1.0, 1.0, 0.08));
    let pill_border = cfg_color(&colors, "pill_border", Color::new(1.0, 1.0, 1.0, 0.04));
    let border = cfg_color(&colors, "border", Color::new(1.0, 1.0, 1.0, 0.10));
    let text_color = cfg_color(&colors, "text", Color::new(1.0, 1.0, 1.0, 0.92));
    let bg_color = cfg_color(&colors, "background", Color::new(18.0 / 255.0, 19.0 / 255.0, 24.0 / 255.0, 0.88));

    let has_cover = has_media && show_cover && art_path.is_some();
    let cover_overlay = opt_color(&w, "cover_overlay")
        .or_else(|| clock.and_then(|c| opt_color(c, "overlay")))
        .unwrap_or_else(|| Color::new(0.0, 0.0, 0.0, 0.28));
    let face = opt_color(&w, "clock_face_color")
        .or_else(|| clock.and_then(|c| opt_color(c, "face_color")))
        .unwrap_or_else(|| Color::new(1.0, 1.0, 1.0, 0.10));
    let hand = opt_color(&w, "clock_hand_color")
        .or_else(|| clock.and_then(|c| opt_color(c, "hand_color")))
        .unwrap_or_else(|| Color::new(1.0, 1.0, 1.0, 0.96));
    let tick = opt_color(&w, "clock_tick_color")
        .or_else(|| clock.and_then(|c| opt_color(c, "tick_color")))
        .unwrap_or_else(|| Color::new(1.0, 1.0, 1.0, 0.78));
    let second = opt_color(&w, "clock_second_color")
        .or_else(|| clock.and_then(|c| opt_color(c, "second_color")))
        .unwrap_or_else(|| cfg_color(&colors, "pill_active", Color::new(0.63, 0.75, 0.92, 1.0)));

    let title_color = opt_color(&w, "title_color").unwrap_or(text_color);
    let artist_color = opt_color(&w, "artist_color").unwrap_or_else(|| text_color.with_alpha(text_color.a * 0.72));
    let album_color = opt_color(&w, "album_color").unwrap_or_else(|| text_color.with_alpha(text_color.a * 0.52));
    let progress_color = opt_color(&w, "progress_color")
        .unwrap_or_else(|| cfg_color(&colors, "pill_active", Color::new(0.63, 0.75, 0.92, 1.0)));
    let ratio = if length_us > 0 {
        (position_us as f32 / length_us as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let status_glyph = match status {
        "playing" => "▶",
        "paused" => "❚❚",
        _ => "■",
    };

    let grad_cfg = w.get("cover_gradient").or_else(|| w.get("gradient"));
    let grad_enabled = vb_opt(grad_cfg, "enabled", true);
    let gradient = if has_media && grad_enabled && palette.len() >= 2 {
        let mix = vf_opt(grad_cfg, "mix", 0.42).clamp(0.0, 1.0);
        let angle = vf_opt(grad_cfg, "angle", 135.0);
        let opacity = vf_opt(grad_cfg, "opacity", 0.92).clamp(0.0, 1.0);
        let blend = |c: Color| {
            Color::new(
                c.r * (1.0 - mix) + bg_color.r * mix,
                c.g * (1.0 - mix) + bg_color.g * mix,
                c.b * (1.0 - mix) + bg_color.b * mix,
                1.0,
            )
        };
        match (
            Color::parse(&palette[0]).map(blend),
            Color::parse(&palette[1]).map(blend),
        ) {
            (Some(c0), Some(c1)) => json!({
                "angle": angle,
                "start": c0.css(),
                "end": c1.css(),
                "opacity": opacity,
            }),
            _ => Value::Null,
        }
    } else {
        Value::Null
    };

    let mut visualizer = Vec::new();
    if vis_reserved {
        let show_bars = status == "playing" || vb(vcfg, "show_when_paused", true);
        let bar_w = ((vis_w - vis_gap * (vis_bars.saturating_sub(1)) as f32) / vis_bars as f32).max(1.0);
        if show_bars {
            for _ in 0..vis_bars {
                let bh = (vis_h * 0.08).max(1.0);
                visualizer.push(json!({
                    "width": bar_w,
                    "height": bh,
                    "radius": bar_w * 0.5,
                    "color": vis_color.css(),
                }));
            }
        }
    }

    json!({
        "version": 1,
        "updated_ms": now_ms,
        "visible": true,
        "has_media": has_media,
        "show_text": text_enabled,
        "show_visualizer": vis_reserved,
        "has_cover": has_cover,
        "no_cover": !has_cover,
        "art_path": art_path,
        "width": panel_w,
        "padding_x": pad_x,
        "padding_y": pad_y,
        "gap": gap,
        "radius": px(vf(frontend_cfg, "pill_radius", 13.0)),
        "border_width": px(vf(frontend_cfg, "border_width", 1.0)),
        "border_color": pill_border.css(),
        "background": pill.css(),
        "gradient": gradient,
        "action": action_from_widget(&w),
        "clock_d": clock_d,
        "cover_radius": cover_radius,
        "cover_overlay": cover_overlay.css(),
        "clock_face_color": face.css(),
        "clock_ring_width": px(1.0),
        "clock_ring_color": border.with_alpha(border.a.max(0.22)).css(),
        "show_clock": show_clock,
        "show_ticks": vb_opt(clock, "show_ticks", vb(&w, "clock_ticks", true)),
        "show_hands": vb_opt(clock, "show_hands", vb(&w, "clock_hands", true)),
        "show_second_hand": vb_opt(clock, "show_second_hand", vb(&w, "clock_second_hand", true)),
        "clock_hand_color": hand.css(),
        "clock_tick_color": tick.css(),
        "clock_second_color": second.css(),
        "text_w": text_w,
        "row_gap": row_gap,
        "font_family": font_family,
        "show_title": show_title,
        "title": title,
        "title_px": title_px,
        "title_color": title_color.css(),
        "title_weight": 600,
        "show_artist": show_artist,
        "artist": artist,
        "artist_px": artist_px,
        "artist_color": artist_color.css(),
        "artist_weight": 500,
        "show_album": show_album,
        "album": album,
        "album_px": album_px,
        "album_color": album_color.css(),
        "album_weight": 400,
        "show_progress": has_media && cfg_show_progress,
        "progress": ratio,
        "progress_h": progress_h,
        "progress_radius": progress_h * 0.5,
        "progress_color": progress_color.css(),
        "progress_track": text_color.with_alpha(0.18).css(),
        "show_status": has_media && cfg_show_status,
        "status_glyph": status_glyph,
        "status_px": status_size,
        "status_color": text_color.css(),
        "visualizer_w": vis_w,
        "visualizer_h": vis_h,
        "visualizer_gap": vis_gap,
        "visualizer": visualizer,
    })
}

fn action_from_widget(wcfg: &Value) -> Value {
    let Some(act) = wcfg.get("on_click").and_then(|v| v.as_object()) else {
        return Value::Null;
    };
    let mut out = Map::new();
    if act.get("hide_osd").and_then(|v| v.as_bool()).unwrap_or(false) {
        out.insert("hide_osd".into(), Value::Bool(true));
    }
    if let Some(s) = act.get("socket").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        out.insert("socket".into(), Value::String(s.to_string()));
    }
    if let Some(s) = act.get("message").and_then(|v| v.as_str()) {
        out.insert("message".into(), Value::String(s.to_string()));
    }
    if out.is_empty() {
        Value::Null
    } else {
        Value::Object(out)
    }
}

fn cfg_color(colors: &Value, key: &str, def: Color) -> Color {
    colors
        .get(key)
        .and_then(|v| v.as_str())
        .and_then(Color::parse)
        .unwrap_or(def)
}

fn opt_color(v: &Value, key: &str) -> Option<Color> {
    v.get(key).and_then(|x| x.as_str()).and_then(Color::parse)
}

fn vf(v: &Value, key: &str, def: f32) -> f32 {
    vf_opt(Some(v), key, def)
}

fn vf_opt(v: Option<&Value>, key: &str, def: f32) -> f32 {
    match v.and_then(|v| v.get(key)) {
        Some(Value::Number(n)) => n.as_f64().map(|x| x as f32).unwrap_or(def),
        Some(Value::String(s)) => s.parse::<f32>().unwrap_or(def),
        _ => def,
    }
}

fn vi(v: &Value, key: &str, def: i64) -> i64 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|x| x as i64)).unwrap_or(def),
        Some(Value::String(s)) => s.parse::<i64>().unwrap_or(def),
        _ => def,
    }
}

fn vb(v: &Value, key: &str, def: bool) -> bool {
    vb_opt(Some(v), key, def)
}

fn vb_opt(v: Option<&Value>, key: &str, def: bool) -> bool {
    match v.and_then(|v| v.get(key)) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => matches!(s.as_str(), "true" | "1" | "yes" | "on"),
        _ => def,
    }
}

fn vs(v: Option<&Value>, key: &str, def: &str) -> String {
    v.and_then(|v| v.get(key))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| def.to_string())
}
