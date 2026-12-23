use crate::state::Snapshot;
use crate::system::SystemSnapshot;
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Serialize)]
pub struct BarItem {
    pub id: String,
    pub text: String,
    pub font: Option<String>,
    pub font_size: Option<f32>,
    pub weight: Option<u16>,
    pub color: Option<String>,
    pub island: Option<String>,
    pub order: Option<i64>,
    pub slots: Option<u32>,
    pub align: Option<String>,
    pub valign: Option<String>,
    pub anchor_center: bool,
    pub beat: u64,
    pub visible: bool,
}

struct TriggerState {
    baseline: Option<f32>,
    last_scalar: Option<f32>,
    last_bool: Option<bool>,
    last_kind: Option<String>,
    cooldown_until: i64,
    initialized: bool,
    temp_armed: bool,
    temp_above_count: u32,
}

impl Default for TriggerState {
    fn default() -> Self {
        Self {
            baseline: None,
            last_scalar: None,
            last_bool: None,
            last_kind: None,
            cooldown_until: 0,
            initialized: false,
            temp_armed: true,
            temp_above_count: 0,
        }
    }
}

pub struct BarContent {
    triggers: HashMap<String, TriggerState>,
    danger: HashMap<String, bool>,
    beats: HashMap<String, u64>,
    last_system_updated_ms: i64,
    notifications_count: u32,
    microphone_active: bool,
}

impl BarContent {
    pub fn new() -> Self {
        Self {
            triggers: HashMap::new(),
            danger: HashMap::new(),
            beats: HashMap::new(),
            last_system_updated_ms: i64::MIN,
            notifications_count: 0,
            microphone_active: false,
        }
    }

    pub fn needed_metrics(cfg: &Value) -> HashSet<String> {
        let mut out = HashSet::new();
        let items = cfg.get("items");
        for island in ["left", "center", "right"] {
            if let Some(arr) = items.and_then(|i| i.get(island)).and_then(|v| v.as_array()) {
                for v in arr {
                    if let Some(name) = v.as_str() {
                        let base = name.split(':').next().unwrap_or(name);
                        if base == "flags" {
                            out.insert("volume".to_string());
                        } else if matches!(base, "battery" | "temperature" | "cpu" | "memory" | "network" | "volume") {
                            out.insert(base.to_string());
                        }
                    }
                }
            }
        }
        out
    }

    pub fn needs_notifications(cfg: &Value) -> bool {
        if !val_bool(Some(cfg), "enabled", true) {
            return false;
        }
        let items = cfg.get("items");
        for island in ["left", "center", "right"] {
            if let Some(arr) = items.and_then(|i| i.get(island)).and_then(|v| v.as_array()) {
                for v in arr {
                    if let Some(name) = v.as_str() {
                        let base = name.split(':').next().unwrap_or(name);
                        if base == "notifications" || base == "flags" {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    pub fn set_notifications_count(&mut self, count: u32) -> bool {
        if self.notifications_count == count {
            return false;
        }
        self.notifications_count = count;
        true
    }

    pub fn needs_microphone(cfg: &Value) -> bool {
        if !val_bool(Some(cfg), "enabled", true) {
            return false;
        }
        let items = cfg.get("items");
        for island in ["left", "center", "right"] {
            if let Some(arr) = items.and_then(|i| i.get(island)).and_then(|v| v.as_array()) {
                for v in arr {
                    if let Some(name) = v.as_str() {
                        let base = name.split(':').next().unwrap_or(name);
                        if base == "flags" {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    pub fn set_microphone_active(&mut self, active: bool) -> bool {
        if self.microphone_active == active {
            return false;
        }
        self.microphone_active = active;
        true
    }

    pub fn trigger(&mut self, cfg: &Value, name: &str) -> bool {
        let lower = name.trim().to_ascii_lowercase();
        let name: &str = match lower.as_str() {
            "temp" => "temperature",
            "mem" | "ram" => "memory",
            "bat" => "battery",
            "net" | "wifi" => "network",
            "vol" => "volume",
            other => other,
        };
        let known = [
            "cpu",
            "memory",
            "temperature",
            "battery",
            "network",
            "volume",
            "clock",
            "bar-workspaces",
            "notifications",
            "flags",
        ];
        if !known.contains(&name) {
            return false;
        }
        let _ = cfg;
        let beat = self.beats.entry(name.to_string()).or_insert(0);
        *beat += 1;
        true
    }

    fn update_semantics(&mut self, cfg: &Value, sys: &SystemSnapshot, now_ms: i64) {
        if sys.updated_ms == self.last_system_updated_ms || sys.updated_ms <= 0 {
            return;
        }
        self.last_system_updated_ms = sys.updated_ms;
        for kind in ["cpu", "memory", "temperature", "battery", "network", "volume"] {
            let wcfg = widget_cfg(cfg, kind);
            let ac = wcfg.and_then(|v| v.get("alert"));
            let st = self.triggers.entry(kind.to_string()).or_default();
            let mut is_danger = false;
            let mut emit = false;
            let mut cooldown_ms = val_i64(ac, "cooldown_ms", default_cooldown(kind)).clamp(100, 60000);
            match kind {
                "temperature" => {
                    if sys.temperature.available {
                        let value = sys.temperature.celsius;
                        let high_th = val_f32(ac, "high", 85.0);
                        let hysteresis = val_f32(ac, "hysteresis", 5.0).max(0.0);
                        let samples = val_i64(ac, "samples", 3).clamp(1, 20) as u32;
                        is_danger = value >= high_th;
                        if st.temp_armed {
                            if value >= high_th {
                                st.temp_above_count = st.temp_above_count.saturating_add(1);
                                if st.temp_above_count >= samples {
                                    if now_ms >= st.cooldown_until {
                                        emit = true;
                                        st.temp_armed = false;
                                        st.temp_above_count = 0;
                                        cooldown_ms = cooldown_ms.max(60000);
                                        st.cooldown_until = now_ms + cooldown_ms;
                                    } else {
                                        st.temp_above_count = 0;
                                    }
                                }
                            } else {
                                st.temp_above_count = 0;
                            }
                        } else if value <= high_th - hysteresis {
                            st.temp_armed = true;
                            st.temp_above_count = 0;
                        }
                    }
                }
                "cpu" | "memory" => {
                    let (available, value) = match kind {
                        "cpu" => (sys.cpu.available, sys.cpu.percent),
                        _ => (sys.memory.available, sys.memory.percent),
                    };
                    if available {
                        let high_th = val_f32(ac, "high", default_high(kind));
                        let delta = val_f32(ac, "delta", default_delta(kind)).max(0.1);
                        is_danger = value >= high_th;
                        if now_ms >= st.cooldown_until {
                            if !st.initialized {
                                st.baseline = Some(value);
                                st.last_scalar = Some(value);
                                st.initialized = true;
                            } else {
                                let base = st.baseline.unwrap_or(value);
                                let jump = value - base;
                                let crossed_high = value >= high_th
                                    && st.last_scalar.map(|l| l < high_th).unwrap_or(false);
                                if jump >= delta || crossed_high {
                                    emit = true;
                                }
                                st.baseline = Some(base * 0.85 + value * 0.15);
                                st.last_scalar = Some(value);
                            }
                        }
                    }
                }
                "battery" => {
                    if sys.battery.available {
                        let status = sys.battery.status.to_ascii_lowercase();
                        let charging = status.contains("charging") || status.contains("full");
                        let low_th = val_f32(ac, "low", 15.0);
                        is_danger = sys.battery.percent <= low_th;
                        if now_ms >= st.cooldown_until {
                            if !st.initialized {
                                st.last_bool = Some(charging);
                                st.last_scalar = Some(sys.battery.percent);
                                st.initialized = true;
                            } else {
                                let changed = st.last_bool.map(|b| b != charging).unwrap_or(false);
                                let crossed_low = sys.battery.percent <= low_th
                                    && st.last_scalar.map(|p| p > low_th).unwrap_or(false);
                                if changed || crossed_low {
                                    emit = true;
                                    cooldown_ms = cooldown_ms.max(1500);
                                }
                                st.last_bool = Some(charging);
                                st.last_scalar = Some(sys.battery.percent);
                            }
                        }
                    }
                }
                "network" => {
                    if sys.network.available {
                        let connected = sys.network.connected;
                        let kind_str = format!("{}:{}", sys.network.kind, sys.network.interface);
                        is_danger = !connected;
                        if now_ms >= st.cooldown_until {
                            if !st.initialized {
                                st.last_bool = Some(connected);
                                st.last_kind = Some(kind_str);
                                st.initialized = true;
                            } else {
                                let changed = st.last_bool.map(|b| b != connected).unwrap_or(false)
                                    || st.last_kind.as_deref() != Some(kind_str.as_str());
                                if changed {
                                    emit = true;
                                }
                                st.last_bool = Some(connected);
                                st.last_kind = Some(kind_str);
                            }
                        }
                    }
                }
                "volume" => {
                    if sys.volume.available {
                        let pct = sys.volume.percent + if sys.volume.muted { 1000.0 } else { 0.0 };
                        if now_ms >= st.cooldown_until {
                            if !st.initialized {
                                st.last_scalar = Some(pct);
                                st.initialized = true;
                            } else {
                                let prev = st.last_scalar.unwrap_or(pct);
                                if (pct - prev).abs() >= 2.0 {
                                    emit = true;
                                    cooldown_ms = cooldown_ms.min(350);
                                    st.last_scalar = Some(pct);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
            self.danger.insert(kind.to_string(), is_danger);
            if emit {
                if kind != "temperature" {
                    st.cooldown_until = now_ms + cooldown_ms;
                }
                let beat = self.beats.entry(kind.to_string()).or_insert(0);
                *beat += 1;
            }
        }
    }

    pub fn collect(
        &mut self,
        cfg: &Value,
        sys: &SystemSnapshot,
        snap: &Snapshot,
        now_ms: i64,
    ) -> Vec<BarItem> {
        if !val_bool(Some(cfg), "enabled", true) {
            return Vec::new();
        }
        self.update_semantics(cfg, sys, now_ms);
        let fresh = sys.updated_ms > 0 && now_ms - sys.updated_ms <= 5000;
        let danger_color = cfg
            .get("danger_color")
            .and_then(|v| v.as_str())
            .unwrap_or("#ff6b6b")
            .to_string();
        let items_cfg = cfg.get("items");
        let mut out = Vec::new();
        let slots = [
            ("left", "left"),
            ("center", "center"),
            ("right", "right"),
        ];
        for (island, key) in slots {
            let Some(arr) = items_cfg.and_then(|i| i.get(key)).and_then(|v| v.as_array()) else {
                continue;
            };
            for (idx, v) in arr.iter().enumerate() {
                let Some(name) = v.as_str() else { continue };
                let name = name.split(':').next().unwrap_or(name);
                if let Some(mut item) = self.builtin_item(
                    name,
                    island,
                    idx as i64,
                    cfg,
                    sys,
                    snap,
                    now_ms,
                    fresh,
                    &danger_color,
                ) {
                    item.island = Some(island.to_string());
                    item.order = Some(idx as i64);
                    out.push(item);
                }
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn builtin_item(
        &self,
        name: &str,
        island: &str,
        order: i64,
        cfg: &Value,
        sys: &SystemSnapshot,
        snap: &Snapshot,
        now_ms: i64,
        fresh: bool,
        danger_color: &str,
    ) -> Option<BarItem> {
        let _ = now_ms;
        let wcfg = widget_cfg(cfg, name);
        let default_icon = match name {
            "cpu" => "C",
            "memory" => "R",
            "temperature" => "T",
            "volume" => "S",
            "battery" => "P",
            _ => "",
        };
        let mut icon = val_str(wcfg, "icon", default_icon).to_string();
        let prefix = val_str(wcfg, "prefix", "").to_string();
        let suffix = val_str(wcfg, "suffix", "").to_string();
        let align = val_str(wcfg, "align", if matches!(name, "clock" | "bar-workspaces" | "network") { "center" } else { "right" }).to_string();
        let valign = wcfg
            .and_then(|v| v.get("valign"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let slots_default: u32 = match name {
            "cpu" => 5,
            "memory" => 6,
            "temperature" => 4,
            "volume" => 4,
            "battery" => 5,
            "network" => 2,
            "clock" => 5,
            "bar-workspaces" => 2,
            "notifications" => 6,
            "flags" => 1,
            _ => 0,
        };
        let slots = val_i64(wcfg, "slots", slots_default as i64).clamp(0, 64) as u32;
        let font = wcfg.and_then(|v| v.get("font")).and_then(|v| v.as_str()).map(|s| s.to_string());
        let font_size = wcfg.and_then(|v| v.get("font_size")).and_then(|v| v.as_f64()).map(|v| v as f32);
        let anchor_center = wcfg
            .and_then(|v| v.get("anchor"))
            .and_then(|v| v.as_str())
            .map(|s| s.eq_ignore_ascii_case("center"))
            .unwrap_or(false);
        let beat = *self.beats.get(name).unwrap_or(&0);
        let is_danger = *self.danger.get(name).unwrap_or(&false);
        let configured_color = wcfg
            .and_then(|v| v.get("color"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        let color = if is_danger {
            Some(danger_color.to_string())
        } else {
            configured_color
        };
        let (text, color_out, align_out) = match name {
            "flags" => {
                let mut mask = 0u32;
                let rows = val_str(wcfg, "braille_rows", "top").to_ascii_lowercase();
                if rows == "bottom" {
                    if self.microphone_active {
                        mask |= 0x02; // dot 2: row 2
                    }
                    if self.notifications_count > 0 {
                        mask |= 0x04; // dot 3: row 3
                    }
                    if sys.volume.available && !sys.volume.muted && sys.volume.percent > 0.0 {
                        mask |= 0x40; // dot 7: row 4
                    }
                } else {
                    if self.microphone_active {
                        mask |= 0x01; // dot 1: row 1
                    }
                    if self.notifications_count > 0 {
                        mask |= 0x02; // dot 2: row 2
                    }
                    if sys.volume.available && !sys.volume.muted && sys.volume.percent > 0.0 {
                        mask |= 0x04; // dot 3: row 3
                    }
                }
                if mask == 0 && val_bool(wcfg, "hide_when_none", false) {
                    return None;
                }
                let text = char::from_u32(0x2800 + mask)
                    .unwrap_or('\u{2800}')
                    .to_string();
                let default_red = "rgba(255, 95, 109, 0.95)".to_string();
                let color_out = color.or_else(|| {
                    Some(
                        wcfg.and_then(|v| v.get("color"))
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string())
                            .unwrap_or(default_red),
                    )
                });
                (text, color_out, align)
            }
            "notifications" => {
                let glyph = val_str(wcfg, "glyph", "\u{f0f3}").to_string();
                let show_count = val_bool(wcfg, "show_count", true);
                let hide_when_zero = val_bool(wcfg, "hide_when_zero", true);
                let count = self.notifications_count;
                if count == 0 && hide_when_zero {
                    return None;
                }
                let text = if show_count {
                    let num = format_number(count as f32, 0, val_bool(wcfg, "pad_zero", false));
                    join_icon(&glyph, &prefix, &num, &suffix)
                } else {
                    glyph
                };
                let active_color = if count > 0 {
                    wcfg.and_then(|v| v.get("active_color"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                } else {
                    None
                };
                (text, active_color, align)
            }
            "clock" => {
                let fmt = val_str(wcfg, "format", "%H:%M").to_string();
                (format_local(&fmt), None, "center".to_string())
            }
            "bar-workspaces" => {
                let text = snap
                    .workspaces
                    .iter()
                    .find(|w| w.active && !w.hidden)
                    .map(|w| if w.index > 0 { w.index.to_string() } else { "1".into() })
                    .unwrap_or_default();
                (text, None, "center".to_string())
            }
            "cpu" => {
                if sys.cpu.available && fresh {
                    let text = format_numeric(
                        "cpu", sys.cpu.percent, sys.cpu.percent, wcfg, 0, true,
                    );
                    (join_icon(&icon, &prefix, &text, &suffix), color, align)
                } else {
                    (join_icon(&icon, &prefix, "--", &suffix), color, align)
                }
            }
            "memory" => {
                if sys.memory.available && fresh {
                    let text = format_numeric(
                        "memory", sys.memory.used_gb, sys.memory.percent, wcfg, 1, true,
                    );
                    (join_icon(&icon, &prefix, &text, &suffix), color, align)
                } else {
                    (join_icon(&icon, &prefix, "--", &suffix), color, align)
                }
            }
            "temperature" => {
                if sys.temperature.available && fresh {
                    let text = format_numeric(
                        "temperature", sys.temperature.celsius, sys.temperature.celsius, wcfg, 0, false,
                    );
                    (join_icon(&icon, &prefix, &text, &suffix), color, align)
                } else {
                    (join_icon(&icon, &prefix, "--", &suffix), color, align)
                }
            }
            "battery" => {
                if sys.battery.available && fresh {
                    if sys.battery.status.to_ascii_lowercase().contains("charging") {
                        icon = val_str(wcfg, "charging_icon", "C").to_string();
                    }
                    let text = format_numeric(
                        "battery", sys.battery.percent, sys.battery.percent, wcfg, 0, true,
                    );
                    (join_icon(&icon, &prefix, &text, &suffix), color, align)
                } else {
                    (join_icon(&icon, &prefix, "--", &suffix), color, align)
                }
            }
            "volume" => {
                if sys.volume.available && fresh {
                    if sys.volume.muted {
                        icon = val_str(wcfg, "muted_icon", "$").to_string();
                    }
                    let text = format_numeric(
                        "volume", sys.volume.percent, sys.volume.percent, wcfg, 0, true,
                    );
                    (join_icon(&icon, &prefix, &text, &suffix), color, align)
                } else {
                    (join_icon(&icon, &prefix, "--", &suffix), color, align)
                }
            }
            "network" => {
                let glyph = val_str(wcfg, "glyph", "\u{f1eb}").to_string();
                let label = val_str(wcfg, "wifi_label", "WLAN").to_string();
                let show_label = val_bool(wcfg, "show_label", false);
                let text = if !sys.network.available || !fresh {
                    "--".to_string()
                } else if show_label {
                    if !sys.network.connected {
                        val_str(wcfg, "offline_label", "OFF").to_string()
                    } else {
                        match sys.network.kind.as_str() {
                            "ethernet" => val_str(wcfg, "ethernet_label", "ETH").to_string(),
                            _ => label,
                        }
                    }
                } else {
                    glyph
                };
                let c = if sys.network.connected && sys.network.available {
                    None
                } else {
                    Some("rgba(255,255,255,0.55)".to_string())
                };
                (text, c, "center".to_string())
            }
            _ => return None,
        };
        if text.trim().is_empty() {
            return None;
        }
        let final_color = if name == "network" { color_out } else { color_out };
        Some(BarItem {
            id: name.to_string(),
            text,
            font,
            font_size,
            weight: Some(600),
            color: final_color,
            island: Some(island.to_string()),
            order: Some(order),
            slots: Some(slots),
            align: Some(align_out),
            valign,
            anchor_center,
            beat,
            visible: true,
        })
    }
}

fn widget_cfg<'a>(cfg: &'a Value, name: &str) -> Option<&'a Value> {
    cfg.get("widgets").and_then(|w| w.get(name))
}

fn val_f32(v: Option<&Value>, key: &str, def: f32) -> f32 {
    match v.and_then(|v| v.get(key)) {
        Some(Value::Number(n)) => n.as_f64().map(|x| x as f32).unwrap_or(def),
        Some(Value::String(s)) => s.parse::<f32>().unwrap_or(def),
        _ => def,
    }
}
fn val_i64(v: Option<&Value>, key: &str, def: i64) -> i64 {
    match v.and_then(|v| v.get(key)) {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|x| x as i64)).unwrap_or(def),
        Some(Value::String(s)) => s.parse::<i64>().unwrap_or(def),
        _ => def,
    }
}
fn val_bool(v: Option<&Value>, key: &str, def: bool) -> bool {
    match v.and_then(|v| v.get(key)) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        Some(Value::String(s)) => matches!(s.as_str(), "true" | "1" | "yes" | "on"),
        _ => def,
    }
}
fn val_str<'a>(v: Option<&'a Value>, key: &str, def: &'a str) -> &'a str {
    v.and_then(|v| v.get(key)).and_then(|x| x.as_str()).unwrap_or(def)
}

fn join_icon(icon: &str, prefix: &str, num: &str, suffix: &str) -> String {
    let mut s = String::new();
    if !icon.is_empty() {
        s.push_str(icon);
        s.push(' ');
    }
    s.push_str(prefix);
    s.push_str(num);
    s.push_str(suffix);
    s
}

fn format_number(value: f32, decimals: usize, pad_zero: bool) -> String {
    let mut num = format!("{:.*}", decimals, value);
    if pad_zero {
        let integer_len = num.split('.').next().unwrap_or("").len();
        if integer_len == 1 {
            num.insert(0, '0');
        }
    }
    num
}

fn format_local(fmt: &str) -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as libc::time_t)
        .unwrap_or(0);
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&secs, &mut tm);
    }
    let Ok(cfmt) = CString::new(fmt) else {
        return String::new();
    };
    let mut buf = [0u8; 256];
    let n = unsafe {
        libc::strftime(
            buf.as_mut_ptr() as *mut libc::c_char,
            buf.len(),
            cfmt.as_ptr(),
            &tm,
        )
    };
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

fn format_numeric(
    kind: &str,
    value: f32,
    fraction_value: f32,
    wcfg: Option<&Value>,
    default_decimals: i64,
    default_pad: bool,
) -> String {
    let display = val_str(wcfg, "display", "value").to_ascii_lowercase();
    if display == "braille_gauge" || display == "gauge" || display == "dot_gauge" {
        let min = val_f32(wcfg, "gauge_min", if kind == "temperature" { 20.0 } else { 0.0 });
        let max = val_f32(wcfg, "gauge_max", 100.0).max(min + 0.01);
        let frac = ((fraction_value - min) / (max - min)).clamp(0.0, 1.0);
        return if display == "braille_gauge" {
            braille_gauge_char(frac).to_string()
        } else {
            let dots = val_i64(wcfg, "gauge_dots", 6).clamp(1, 16) as usize;
            let filled = val_str(wcfg, "gauge_filled", "●");
            let empty = val_str(wcfg, "gauge_empty", "○");
            let n = (frac * dots as f32).round().clamp(0.0, dots as f32) as usize;
            format!("{}{}", filled.repeat(n), empty.repeat(dots.saturating_sub(n)))
        };
    }
    let dec = val_i64(wcfg, "decimals", default_decimals).clamp(0, 3) as usize;
    let pad = val_bool(wcfg, "pad_zero", default_pad);
    let num = format_number(value, dec, pad);
    if display == "braille" {
        let sign = val_bool(wcfg, "braille_number_sign", true);
        let mut out = String::new();
        if sign {
            out.push('\u{283c}');
        }
        out.push_str(&braille_digits(&num));
        out
    } else {
        num
    }
}

fn braille_digits(s: &str) -> String {
    const DIGITS: [char; 10] = [
        '\u{281a}', '\u{2801}', '\u{2803}', '\u{2809}', '\u{2819}',
        '\u{2811}', '\u{280b}', '\u{281b}', '\u{2813}', '\u{280a}',
    ];
    let mut out = String::new();
    for ch in s.chars() {
        if let Some(d) = ch.to_digit(10) {
            out.push(DIGITS[d as usize]);
        } else {
            out.push(ch);
        }
    }
    out
}

fn braille_gauge_char(frac: f32) -> char {
    // Fill one 2x4 Braille cell bottom-up: left column then right column.
    const ORDER: [u32; 8] = [0x40, 0x04, 0x02, 0x01, 0x80, 0x20, 0x10, 0x08];
    let frac = frac.clamp(0.0, 1.0);
    let mut n = (frac * 8.0).round() as usize;
    if frac > 0.0 && n == 0 {
        n = 1;
    }
    let mut mask = 0u32;
    for &bit in ORDER.iter().take(n.min(8)) {
        mask |= bit;
    }
    char::from_u32(0x2800 + mask).unwrap_or(' ')
}

fn default_delta(kind: &str) -> f32 {
    match kind {
        "cpu" => 22.0,
        "memory" => 6.0,
        _ => 10.0,
    }
}
fn default_high(kind: &str) -> f32 {
    match kind {
        "cpu" => 78.0,
        "memory" => 88.0,
        _ => 90.0,
    }
}
fn default_cooldown(kind: &str) -> i64 {
    match kind {
        "cpu" => 4500,
        "memory" => 7000,
        "temperature" => 60000,
        "battery" => 2500,
        "network" => 2000,
        "volume" => 450,
        _ => 3000,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Snapshot;
    use crate::system::{BatteryInfo, CpuInfo, MemoryInfo, NetworkInfo, SystemSnapshot, TemperatureInfo, VolumeInfo};
    use serde_json::json;

    fn base_sys(updated_ms: i64) -> SystemSnapshot {
        SystemSnapshot {
            version: 2,
            updated_ms,
            battery: BatteryInfo::default(),
            temperature: TemperatureInfo::default(),
            cpu: CpuInfo::default(),
            memory: MemoryInfo::default(),
            network: NetworkInfo::default(),
            volume: VolumeInfo::default(),
        }
    }

    fn temp_cfg() -> Value {
        json!({
            "enabled": true,
            "danger_color": "#ff6b6b",
            "items": { "left": ["temperature"], "center": [], "right": [] },
            "widgets": {
                "temperature": {
                    "alert": { "high": 85, "hysteresis": 5, "samples": 3, "cooldown_ms": 60000 }
                }
            }
        })
    }

    fn collect_temp(bc: &mut BarContent, cfg: &Value, now_ms: i64, celsius: f32) -> BarItem {
        let mut sys = base_sys(now_ms);
        sys.temperature = TemperatureInfo { available: true, celsius };
        let items = bc.collect(cfg, &sys, &Snapshot::default(), now_ms);
        items.into_iter().find(|i| i.id == "temperature").expect("temperature item")
    }

    #[test]
    fn temperature_requires_sustained_high_and_hysteresis_rearm() {
        let cfg = temp_cfg();
        let mut bc = BarContent::new();
        let mut now = 1_000;

        // Below threshold: no alert, not danger.
        for t in [83.0, 84.0, 84.5] {
            now += 1000;
            let it = collect_temp(&mut bc, &cfg, now, t);
            assert_eq!(it.beat, 0);
            assert!(it.color.is_none());
        }

        // First two high samples do not alert; third one does.
        now += 1000;
        let it = collect_temp(&mut bc, &cfg, now, 86.0);
        assert_eq!(it.beat, 0);
        assert_eq!(it.color.as_deref(), Some("#ff6b6b"));
        now += 1000;
        let it = collect_temp(&mut bc, &cfg, now, 86.0);
        assert_eq!(it.beat, 0);
        now += 1000;
        let it = collect_temp(&mut bc, &cfg, now, 86.0);
        assert_eq!(it.beat, 1);
        assert_eq!(it.color.as_deref(), Some("#ff6b6b"));

        // Staying high does not re-trigger.
        for _ in 0..4 {
            now += 1000;
            assert_eq!(collect_temp(&mut bc, &cfg, now, 87.0).beat, 1);
        }

        // Dropping below high but above high-hysteresis clears danger,
        // but does not re-arm yet.
        now += 1000;
        let it = collect_temp(&mut bc, &cfg, now, 83.0);
        assert!(it.color.is_none());
        assert_eq!(it.beat, 1);
        for _ in 0..3 {
            now += 1000;
            assert_eq!(collect_temp(&mut bc, &cfg, now, 86.0).beat, 1);
        }

        // Drop to <= high - hysteresis re-arms.
        now += 1000;
        collect_temp(&mut bc, &cfg, now, 80.0);

        // Cooldown is long; wait it out, then three fresh high samples beat again.
        now += 60_000;
        for _ in 0..2 {
            now += 1000;
            assert_eq!(collect_temp(&mut bc, &cfg, now, 86.0).beat, 1);
        }
        now += 1000;
        assert_eq!(collect_temp(&mut bc, &cfg, now, 86.0).beat, 2);
    }

    #[test]
    fn temperature_short_spike_does_not_alert() {
        let cfg = temp_cfg();
        let mut bc = BarContent::new();
        let mut now = 1_000;
        for t in [86.0, 86.0, 70.0, 86.0, 86.0, 70.0] {
            now += 1000;
            assert_eq!(collect_temp(&mut bc, &cfg, now, t).beat, 0);
        }
    }

    #[test]
    fn volume_mute_and_battery_charging_swap_icons() {
        let cfg = json!({
            "enabled": true,
            "items": { "left": [], "center": [], "right": ["volume", "battery"] },
            "widgets": {
                "volume": { "icon": "S", "pad_zero": true },
                "battery": { "icon": "P", "pad_zero": true }
            }
        });
        let mut bc = BarContent::new();
        let mut sys = base_sys(5_000);
        sys.volume = VolumeInfo { available: true, percent: 7.0, muted: true };
        sys.battery = BatteryInfo { available: true, percent: 99.0, status: "Charging".into() };
        let items = bc.collect(&cfg, &sys, &Snapshot::default(), 5_000);
        let vol = items.iter().find(|i| i.id == "volume").unwrap();
        let bat = items.iter().find(|i| i.id == "battery").unwrap();
        assert_eq!(vol.text, "$ 07");
        assert_eq!(bat.text, "C 99");
    }

    #[test]
    fn notifications_item_hides_at_zero_and_shows_count() {
        let cfg = json!({
            "enabled": true,
            "items": { "left": [], "center": [], "right": ["notifications"] },
            "widgets": {
                "notifications": {
                    "glyph": "N",
                    "show_count": true,
                    "hide_when_zero": true,
                    "active_color": "#ffcc66"
                }
            }
        });
        let mut bc = BarContent::new();
        let sys = base_sys(5_000);
        let items = bc.collect(&cfg, &sys, &Snapshot::default(), 5_000);
        assert!(items.iter().all(|i| i.id != "notifications"));
        assert!(bc.set_notifications_count(3));
        assert!(!bc.set_notifications_count(3));
        let items = bc.collect(&cfg, &sys, &Snapshot::default(), 5_000);
        let it = items.iter().find(|i| i.id == "notifications").unwrap();
        assert_eq!(it.text, "N 3");
        assert_eq!(it.color.as_deref(), Some("#ffcc66"));
        assert!(!BarContent::needs_notifications(&cfg) == false);
        let empty = json!({"enabled": true, "items": {"left": [], "center": [], "right": []}});
        assert!(!BarContent::needs_notifications(&empty));
    }

    #[test]
    fn numeric_display_modes() {
        let cfg = json!({
            "display": "braille",
            "braille_number_sign": true
        });
        let s = format_numeric("cpu", 3.0, 3.0, Some(&cfg), 0, true);
        assert_eq!(s, "\u{283c}\u{281a}\u{2809}");
        assert_eq!(braille_digits("03"), "\u{281a}\u{2809}");
        let g = json!({"display": "braille_gauge"});
        assert_eq!(format_numeric("cpu", 0.0, 0.0, Some(&g), 0, true), "\u{2800}");
        assert_eq!(format_numeric("cpu", 100.0, 100.0, Some(&g), 0, true), "\u{28ff}");
        let d = json!({"display": "dot_gauge", "gauge_dots": 4});
        assert_eq!(format_numeric("battery", 50.0, 50.0, Some(&d), 0, true), "●●○○");
    }

    #[test]
    fn widget_color_override_applies_to_item() {
        let cfg = json!({
            "enabled": true,
            "items": { "left": ["cpu"], "center": [], "right": [] },
            "widgets": {
                "cpu": { "icon": "C", "color": "rgba(255,255,255,0.88)" }
            }
        });
        let mut bc = BarContent::new();
        let mut sys = base_sys(5_000);
        sys.cpu = CpuInfo { available: true, percent: 22.0 };
        let items = bc.collect(&cfg, &sys, &Snapshot::default(), 5_000);
        let it = items.iter().find(|i| i.id == "cpu").unwrap();
        assert_eq!(it.color.as_deref(), Some("rgba(255,255,255,0.88)"));
    }

    #[test]
    fn braille_flags_encode_mic_notification_volume() {
        let cfg = json!({
            "enabled": true,
            "items": { "left": [], "center": ["flags"], "right": [] },
            "widgets": { "flags": { "font_size": 16, "slots": 1 } }
        });
        let mut bc = BarContent::new();
        let mut sys = base_sys(5_000);
        sys.volume = VolumeInfo { available: true, percent: 40.0, muted: false };
        let snap = Snapshot::default();
        let text = |bc: &mut BarContent, sys: &crate::system::SystemSnapshot| {
            let items = bc.collect(&cfg, sys, &snap, 5_000);
            let it = items.iter().find(|i| i.id == "flags").unwrap();
            it.text.clone()
        };
        assert_eq!(text(&mut bc, &sys), "\u{2804}");
        bc.set_microphone_active(true);
        assert_eq!(text(&mut bc, &sys), "\u{2805}");
        bc.set_microphone_active(false);
        bc.set_notifications_count(1);
        assert_eq!(text(&mut bc, &sys), "\u{2806}");
        bc.set_microphone_active(true);
        assert_eq!(text(&mut bc, &sys), "\u{2807}");
        bc.set_notifications_count(0);
        bc.set_microphone_active(false);
        sys.volume.muted = true;
        assert_eq!(text(&mut bc, &sys), "\u{2800}");
        sys.volume.muted = false;
        sys.volume.percent = 0.0;
        assert_eq!(text(&mut bc, &sys), "\u{2800}");
        sys.volume.percent = 30.0;
        bc.set_notifications_count(1);
        bc.set_microphone_active(true);
        assert_eq!(text(&mut bc, &sys), "\u{2807}");
        let cfg_bottom = json!({
            "enabled": true,
            "items": { "left": [], "center": ["flags"], "right": [] },
            "widgets": { "flags": { "font_size": 20, "braille_rows": "bottom" } }
        });
        bc.set_microphone_active(false);
        bc.set_notifications_count(0);
        sys.volume.muted = false;
        sys.volume.percent = 30.0;
        let items = bc.collect(&cfg_bottom, &sys, &snap, 5_000);
        let it = items.iter().find(|i| i.id == "flags").unwrap();
        assert_eq!(it.text, "\u{2840}");
        assert!(BarContent::needs_microphone(&cfg));
        assert!(BarContent::needs_notifications(&cfg));
        assert!(BarContent::needed_metrics(&cfg).contains("volume"));
    }

    #[test]
    fn formatting_helpers() {
        assert_eq!(format_number(3.0, 0, true), "03");
        assert_eq!(format_number(4.3, 1, true), "04.3");
        assert_eq!(format_number(99.0, 0, true), "99");
        assert_eq!(format_number(7.0, 0, false), "7");
        assert_eq!(join_icon("C", "", "03", ""), "C 03");
        assert_eq!(join_icon("", "", "03", ""), "03");
        assert_eq!(join_icon("T", "<", "46", ">"), "T <46>");
    }
}
