#[derive(Clone, Copy, Debug)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("transparent") {
            return Some(Self::new(0.0, 0.0, 0.0, 0.0));
        }
        if let Some(hex) = s.strip_prefix('#') {
            let b = hex.as_bytes();
            let d = |i: usize| -> Option<u8> { b.get(i).and_then(|c| hex_val(*c)) };
            return match b.len() {
                3 => Some(Self::new(
                    (d(0)? * 17) as f32 / 255.0,
                    (d(1)? * 17) as f32 / 255.0,
                    (d(2)? * 17) as f32 / 255.0,
                    1.0,
                )),
                6 => Some(Self::new(
                    (d(0)? * 16 + d(1)?) as f32 / 255.0,
                    (d(2)? * 16 + d(3)?) as f32 / 255.0,
                    (d(4)? * 16 + d(5)?) as f32 / 255.0,
                    1.0,
                )),
                8 => Some(Self::new(
                    (d(0)? * 16 + d(1)?) as f32 / 255.0,
                    (d(2)? * 16 + d(3)?) as f32 / 255.0,
                    (d(4)? * 16 + d(5)?) as f32 / 255.0,
                    (d(6)? * 16 + d(7)?) as f32 / 255.0,
                )),
                _ => None,
            };
        }
        let lower = s.to_ascii_lowercase();
        if lower.starts_with("rgb(") || lower.starts_with("rgba(") {
            let open = s.find('(')?;
            let close = s.find(')')?;
            if close <= open {
                return None;
            }
            let inner = &s[open + 1..close];
            let mut vals = [0.0f32; 4];
            let mut pct = [false; 4];
            let mut n = 0usize;
            for part in inner.split(|c: char| c == ',' || c.is_whitespace()) {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                if n >= 4 {
                    break;
                }
                let (num, is_pct) = match part.strip_suffix('%') {
                    Some(v) => (v, true),
                    None => (part, false),
                };
                let v: f32 = num.trim().parse().ok()?;
                vals[n] = v;
                pct[n] = is_pct;
                n += 1;
            }
            if n < 3 {
                return None;
            }
            let comp = |i: usize| -> f32 {
                let v = if pct[i] { vals[i] / 100.0 } else { vals[i] / 255.0 };
                v.clamp(0.0, 1.0)
            };
            let a = if n >= 4 {
                let mut a = if pct[3] { vals[3] / 100.0 } else { vals[3] };
                if a > 1.0 {
                    a /= 255.0;
                }
                a.clamp(0.0, 1.0)
            } else {
                1.0
            };
            return Some(Self::new(comp(0), comp(1), comp(2), a));
        }
        None
    }

    pub fn with_alpha(mut self, a: f32) -> Self {
        self.a = a.clamp(0.0, 1.0);
        self
    }

    pub fn css(self) -> String {
        let r = (self.r.clamp(0.0, 1.0) * 255.0).round() as u32;
        let g = (self.g.clamp(0.0, 1.0) * 255.0).round() as u32;
        let b = (self.b.clamp(0.0, 1.0) * 255.0).round() as u32;
        format!("rgba({r}, {g}, {b}, {:.3})", self.a.clamp(0.0, 1.0))
    }
}

fn hex_val(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}
