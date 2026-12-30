use crate::error::{AppError, AppResult};
use crate::models::ColorGradeSettings;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rayon::prelude::*;
use std::fmt::Write as _;
use std::fs;
use std::io::Cursor;
use std::path::Path;

pub const MAX_CUBE_FILE_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_LUT_DIM: usize = 65;

#[derive(Debug, Clone)]
pub struct CubeLut3D {
    pub title: String,
    pub size: usize,
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
    pub data: Vec<[f32; 3]>,
}

impl CubeLut3D {
    pub fn sample(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n = self.size;
        if n < 2 || self.data.len() < n * n * n {
            return rgb;
        }
        let max_idx = (n - 1) as f32;
        let norm = |c: f32, i: usize| -> f32 {
            let lo = self.domain_min[i];
            let hi = self.domain_max[i];
            let span = hi - lo;
            if span.abs() < 1e-6 {
                0.0
            } else {
                ((c - lo) / span).clamp(0.0, 1.0)
            }
        };

        let rx = norm(rgb[0], 0) * max_idx;
        let gy = norm(rgb[1], 1) * max_idx;
        let bz = norm(rgb[2], 2) * max_idx;

        let r0 = (rx.floor() as usize).min(n - 1);
        let g0 = (gy.floor() as usize).min(n - 1);
        let b0 = (bz.floor() as usize).min(n - 1);
        let r1 = (r0 + 1).min(n - 1);
        let g1 = (g0 + 1).min(n - 1);
        let b1 = (b0 + 1).min(n - 1);

        let fr = rx - r0 as f32;
        let fg = gy - g0 as f32;
        let fb = bz - b0 as f32;

        let at = |r: usize, g: usize, b: usize| -> [f32; 3] {
            let idx = (b * n + g) * n + r;
            self.data.get(idx).copied().unwrap_or([0.0, 0.0, 0.0])
        };

        let lerp3 = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
            [
                a[0] + (b[0] - a[0]) * t,
                a[1] + (b[1] - a[1]) * t,
                a[2] + (b[2] - a[2]) * t,
            ]
        };

        let c00 = lerp3(at(r0, g0, b0), at(r1, g0, b0), fr);
        let c10 = lerp3(at(r0, g1, b0), at(r1, g1, b0), fr);
        let c01 = lerp3(at(r0, g0, b1), at(r1, g0, b1), fr);
        let c11 = lerp3(at(r0, g1, b1), at(r1, g1, b1), fr);

        let c0 = lerp3(c00, c10, fg);
        let c1 = lerp3(c01, c11, fg);
        lerp3(c0, c1, fb)
    }
}

pub fn parse_cube_str(raw: &str) -> AppResult<CubeLut3D> {
    if raw.len() as u64 > MAX_CUBE_FILE_BYTES {
        return Err(AppError::Message(format!(
            ".cube LUT file exceeds maximum allowed size ({} MB).",
            MAX_CUBE_FILE_BYTES / (1024 * 1024)
        )));
    }
    let mut title = String::from("Custom LUT");
    let mut size: Option<usize> = None;
    let mut size_1d: Option<usize> = None;
    let mut domain_min = [0.0_f32, 0.0, 0.0];
    let mut domain_max = [1.0_f32, 1.0, 1.0];
    let mut data: Vec<[f32; 3]> = Vec::new();
    let max_entries = MAX_LUT_DIM * MAX_LUT_DIM * MAX_LUT_DIM;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let upper = trimmed.to_ascii_uppercase();
        if upper.starts_with("TITLE") {
            let rest = trimmed[5..].trim().trim_matches('"').trim();
            if !rest.is_empty() {
                title = rest.to_string();
            }
            continue;
        }
        if upper.starts_with("LUT_3D_SIZE") {
            let n_str = trimmed.split_whitespace().nth(1).unwrap_or("");
            let n: usize = n_str
                .parse()
                .map_err(|_| AppError::Message(format!("Invalid LUT_3D_SIZE value: {n_str}")))?;
            if !(2..=MAX_LUT_DIM).contains(&n) {
                return Err(AppError::Message(format!(
                    "LUT_3D_SIZE out of supported range (2..={MAX_LUT_DIM}): {n}"
                )));
            }
            size = Some(n);
            data.reserve(n * n * n);
            continue;
        }
        if upper.starts_with("LUT_1D_SIZE") {
            let n_str = trimmed.split_whitespace().nth(1).unwrap_or("");
            let n: usize = n_str
                .parse()
                .map_err(|_| AppError::Message(format!("Invalid LUT_1D_SIZE value: {n_str}")))?;
            if !(2..=65_536).contains(&n) {
                return Err(AppError::Message(format!(
                    "LUT_1D_SIZE out of supported range (2..=65536): {n}"
                )));
            }
            size_1d = Some(n);
            data.reserve(n);
            continue;
        }
        if upper.starts_with("DOMAIN_MIN") {
            let raw_vals: Vec<&str> = trimmed.split_whitespace().skip(1).take(3).collect();
            if raw_vals.len() != 3 {
                return Err(AppError::Message(
                    "DOMAIN_MIN must contain exactly 3 numeric values.".to_string(),
                ));
            }
            for (i, s) in raw_vals.iter().enumerate() {
                let v = s
                    .parse::<f32>()
                    .map_err(|_| AppError::Message(format!("Invalid DOMAIN_MIN value: {s}")))?;
                if !v.is_finite() || !(-10.0..=10.0).contains(&v) {
                    return Err(AppError::Message(format!(
                        "DOMAIN_MIN value out of bounds (-10.0..=10.0): {v}"
                    )));
                }
                domain_min[i] = v;
            }
            continue;
        }
        if upper.starts_with("DOMAIN_MAX") {
            let raw_vals: Vec<&str> = trimmed.split_whitespace().skip(1).take(3).collect();
            if raw_vals.len() != 3 {
                return Err(AppError::Message(
                    "DOMAIN_MAX must contain exactly 3 numeric values.".to_string(),
                ));
            }
            for (i, s) in raw_vals.iter().enumerate() {
                let v = s
                    .parse::<f32>()
                    .map_err(|_| AppError::Message(format!("Invalid DOMAIN_MAX value: {s}")))?;
                if !v.is_finite() || !(-10.0..=10.0).contains(&v) {
                    return Err(AppError::Message(format!(
                        "DOMAIN_MAX value out of bounds (-10.0..=10.0): {v}"
                    )));
                }
                domain_max[i] = v;
            }
            continue;
        }
        if upper.starts_with("LUT_3D_INPUT_RANGE") || upper.starts_with("LUT_1D_INPUT_RANGE") {
            let raw_vals: Vec<&str> = trimmed.split_whitespace().skip(1).take(2).collect();
            if raw_vals.len() == 2 {
                if let (Ok(lo), Ok(hi)) = (raw_vals[0].parse::<f32>(), raw_vals[1].parse::<f32>()) {
                    if lo.is_finite()
                        && hi.is_finite()
                        && (-10.0..=10.0).contains(&lo)
                        && (-10.0..=10.0).contains(&hi)
                        && lo < hi
                    {
                        domain_min = [lo, lo, lo];
                        domain_max = [hi, hi, hi];
                    }
                }
            }
            continue;
        }

        let mut parts = trimmed.split_whitespace();
        let (Some(rs), Some(gs), Some(bs)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if let (Ok(r), Ok(g), Ok(b)) = (rs.parse::<f32>(), gs.parse::<f32>(), bs.parse::<f32>()) {
            if !r.is_finite()
                || !g.is_finite()
                || !b.is_finite()
                || !(-2.0..=10.0).contains(&r)
                || !(-2.0..=10.0).contains(&g)
                || !(-2.0..=10.0).contains(&b)
            {
                return Err(AppError::Message(
                    ".cube LUT contains non-finite or out-of-range RGB values (allowed: -2.0..=10.0)."
                        .to_string(),
                ));
            }
            if data.len() >= max_entries {
                return Err(AppError::Message(format!(
                    ".cube LUT exceeds maximum supported entry count ({max_entries})."
                )));
            }
            data.push([r, g, b]);
        }
    }

    for i in 0..3 {
        if domain_min[i] >= domain_max[i] {
            return Err(AppError::Message(
                "Invalid .cube LUT domain: DOMAIN_MIN must be strictly less than DOMAIN_MAX."
                    .to_string(),
            ));
        }
    }

    if let Some(n1d) = size_1d {
        if data.len() < n1d {
            return Err(AppError::Message(format!(
                "Incomplete 1D .cube LUT: expected {n1d} RGB entries, found {}.",
                data.len()
            )));
        }
        data.truncate(n1d);
        let sample_1d = |v: f32, ch: usize| -> f32 {
            let lo = domain_min[ch];
            let hi = domain_max[ch];
            let norm = ((v - lo) / (hi - lo).max(1e-6)).clamp(0.0, 1.0);
            let fx = norm * (n1d - 1) as f32;
            let i0 = (fx.floor() as usize).min(n1d - 1);
            let i1 = (i0 + 1).min(n1d - 1);
            let t = fx - i0 as f32;
            data[i0][ch] + (data[i1][ch] - data[i0][ch]) * t
        };
        const N3: usize = 33;
        let denom = (N3 - 1) as f32;
        let mut lut3d = Vec::with_capacity(N3 * N3 * N3);
        for bi in 0..N3 {
            let bv = domain_min[2] + (domain_max[2] - domain_min[2]) * (bi as f32 / denom);
            let bo = sample_1d(bv, 2);
            for gi in 0..N3 {
                let gv = domain_min[1] + (domain_max[1] - domain_min[1]) * (gi as f32 / denom);
                let go = sample_1d(gv, 1);
                for ri in 0..N3 {
                    let rv = domain_min[0] + (domain_max[0] - domain_min[0]) * (ri as f32 / denom);
                    let ro = sample_1d(rv, 0);
                    lut3d.push([ro, go, bo]);
                }
            }
        }
        return Ok(CubeLut3D {
            title,
            size: N3,
            domain_min,
            domain_max,
            data: lut3d,
        });
    }

    let n = size.ok_or_else(|| {
        AppError::Message("Missing LUT_3D_SIZE or LUT_1D_SIZE header in .cube file.".to_string())
    })?;
    let expected = n * n * n;
    if data.len() < expected {
        return Err(AppError::Message(format!(
            "Incomplete .cube LUT: expected {expected} RGB entries for size {n}, found {}.",
            data.len()
        )));
    }
    data.truncate(expected);

    Ok(CubeLut3D {
        title,
        size: n,
        domain_min,
        domain_max,
        data,
    })
}

pub fn load_cube_file(path: &Path) -> AppResult<CubeLut3D> {
    let meta = fs::metadata(path)
        .map_err(|e| AppError::Message(format!("Could not read .cube LUT metadata: {e}")))?;
    if !meta.is_file() {
        return Err(AppError::Message(
            "Selected .cube LUT path is not a regular file.".to_string(),
        ));
    }
    if meta.len() > MAX_CUBE_FILE_BYTES {
        return Err(AppError::Message(format!(
            ".cube LUT file exceeds maximum allowed size ({} MB).",
            MAX_CUBE_FILE_BYTES / (1024 * 1024)
        )));
    }
    let raw = fs::read_to_string(path)
        .map_err(|e| AppError::Message(format!("Could not read .cube LUT file: {e}")))?;
    let mut lut = parse_cube_str(&raw)?;
    if lut.title == "Custom LUT" {
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            let clean = stem.trim();
            if !clean.is_empty() {
                lut.title = clean.to_string();
            }
        }
    }
    Ok(lut)
}

#[inline]
fn apply_preset_look(rgb: [f32; 3], preset: &str, custom_lut: Option<&CubeLut3D>) -> [f32; 3] {
    let [mut r, mut g, mut b] = rgb;
    match preset.trim().to_ascii_lowercase().as_str() {
        "studio-clean" => {
            r = ((r - 0.5) * 1.07 + 0.5) * 1.015;
            g = (g - 0.5) * 1.07 + 0.5;
            b = ((b - 0.5) * 1.07 + 0.5) * 0.99;
            let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            r = l + (r - l) * 1.08;
            g = l + (g - l) * 1.08;
            b = l + (b - l) * 1.08;
            [r, g, b]
        }
        "warm-film" => {
            r = 0.03 + r * 0.955;
            g = 0.015 + g * 0.955;
            b = 0.025 + b * 0.91;
            let l = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
            r += 0.055 * l;
            g += 0.022 * l;
            b -= 0.035 * l;
            r = (r - 0.5) * 1.06 + 0.5;
            g = (g - 0.5) * 1.06 + 0.5;
            b = (b - 0.5) * 1.06 + 0.5;
            [r, g, b]
        }
        "teal-orange" => {
            let l = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
            let sh = (1.0 - l).powf(1.6);
            let hi = l.powf(1.4);
            r += hi * 0.085 - sh * 0.055;
            g += hi * 0.015 + sh * 0.022;
            b += sh * 0.085 - hi * 0.075;
            r = (r - 0.5) * 1.12 + 0.5;
            g = (g - 0.5) * 1.12 + 0.5;
            b = (b - 0.5) * 1.12 + 0.5;
            [r, g, b]
        }
        "moody-oled" => {
            r = (r.max(0.0)).powf(1.18) * 0.97;
            g = (g.max(0.0)).powf(1.16) * 0.98;
            b = (b.max(0.0)).powf(1.14) * 1.02;
            let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            r = (l + (r - l) * 0.84 - 0.5) * 1.15 + 0.5;
            g = (l + (g - l) * 0.84 - 0.5) * 1.15 + 0.5;
            b = (l + (b - l) * 0.84 - 0.5) * 1.15 + 0.5;
            [r, g, b]
        }
        "crisp-daylight" => {
            r = (r - 0.5) * 1.12 + 0.51;
            g = (g - 0.5) * 1.12 + 0.51;
            b = (b - 0.5) * 1.12 + 0.525;
            let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            r = l + (r - l) * 1.16;
            g = l + (g - l) * 1.16;
            b = l + (b - l) * 1.16;
            [r, g, b]
        }
        "bw-silver" => {
            let l = (0.299 * r + 0.587 * g + 0.114 * b).clamp(0.0, 1.0);
            let s = (l - 0.5) * 1.24 + 0.5;
            [s, s, s]
        }
        "custom" => {
            if let Some(lut) = custom_lut {
                lut.sample([r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)])
            } else {
                [r, g, b]
            }
        }
        _ => [r, g, b],
    }
}

/// Evaluates the exact 7-stage Pro Color Grade pipeline (mirrors the WebGL2 GLSL shader).
pub fn evaluate_rgb(
    rgb: [f32; 3],
    s: &ColorGradeSettings,
    custom_lut: Option<&CubeLut3D>,
) -> [f32; 3] {
    let mut r = rgb[0];
    let mut g = rgb[1];
    let mut b = rgb[2];

    // 1. Exposure
    let exp_mult = 2.0_f32.powf((s.exposure as f32).clamp(-2.0, 2.0));
    r *= exp_mult;
    g *= exp_mult;
    b *= exp_mult;

    // 2. White Balance (Temperature & Tint)
    let temp = (s.temperature as f32).clamp(-1.0, 1.0);
    let tint = (s.tint as f32).clamp(-1.0, 1.0);
    r *= 1.0 + temp * 0.22 + tint * 0.08;
    g *= 1.0 - tint * 0.14;
    b *= 1.0 - temp * 0.22 + tint * 0.08;

    // 3. 3-Way Color Balance (Lift, Gain, Gamma)
    let bal = |c: f32, lift: f64, gamma: f64, gain: f64| -> f32 {
        let li = (lift as f32).clamp(-0.3, 0.3);
        let ga = (gamma as f32).clamp(-0.3, 0.3);
        let gn = (gain as f32).clamp(-0.3, 0.3);
        let lifted = c + li * (1.0 - c.clamp(0.0, 1.0));
        let gained = lifted * (1.0 + gn);
        gained.max(0.0).powf(1.0 / (1.0 + ga).max(0.25))
    };
    r = bal(r, s.lift_r, s.gamma_r, s.gain_r);
    g = bal(g, s.lift_g, s.gamma_g, s.gain_g);
    b = bal(b, s.lift_b, s.gamma_b, s.gain_b);

    // 4. Highlights & Shadows
    let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
    let sh_mask = (1.0 - luma).powf(2.2);
    let hi_mask = luma.powf(2.2);
    let sh = (s.shadows as f32).clamp(-1.0, 1.0);
    let hi = (s.highlights as f32).clamp(-1.0, 1.0);
    let tone = |c: f32| -> f32 {
        let c1 = c + c * (sh * 0.65 * sh_mask) + (sh * 0.08 * sh_mask);
        c1 + (hi * 0.45 * hi_mask) * (1.0 - 0.35 * hi_mask)
    };
    r = tone(r);
    g = tone(g);
    b = tone(b);

    // 5. Contrast (pivot 0.5)
    let con_mult = 1.0 + (s.contrast as f32).clamp(-1.0, 1.0) * 0.85;
    r = (r - 0.5) * con_mult + 0.5;
    g = (g - 0.5) * con_mult + 0.5;
    b = (b - 0.5) * con_mult + 0.5;

    // 6. Vibrance & Saturation
    let luma2 = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    let sat_lvl = (max_c - min_c).clamp(0.0, 1.0);
    let sat = (s.saturation as f32).clamp(-1.0, 1.0);
    let vib = (s.vibrance as f32).clamp(-1.0, 1.0);
    let factor = (1.0 + sat + vib * (1.0 - sat_lvl) * 0.85).max(0.0);
    r = luma2 + (r - luma2) * factor;
    g = luma2 + (g - luma2) * factor;
    b = luma2 + (b - luma2) * factor;

    // 7. LUT Preset blend
    let intensity = (s.lut_intensity as f32).clamp(0.0, 1.0);
    if intensity > 0.001 && !s.lut_preset.trim().eq_ignore_ascii_case("none") {
        let base = [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)];
        let lut_rgb = apply_preset_look(base, &s.lut_preset, custom_lut);
        r = base[0] + (lut_rgb[0] - base[0]) * intensity;
        g = base[1] + (lut_rgb[1] - base[1]) * intensity;
        b = base[2] + (lut_rgb[2] - base[2]) * intensity;
    }

    // 8. Clamp to valid display range
    [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)]
}

pub fn bake_cube_string(
    s: &ColorGradeSettings,
    custom_lut: Option<&CubeLut3D>,
    size: usize,
) -> String {
    let n = size.clamp(2, 65);
    let mut out = String::with_capacity(n * n * n * 28 + 128);
    out.push_str("TITLE \"Scrcpy Cam Studio Pro Grade\"\n");
    let _ = writeln!(out, "LUT_3D_SIZE {n}");
    out.push_str("DOMAIN_MIN 0.0 0.0 0.0\n");
    out.push_str("DOMAIN_MAX 1.0 1.0 1.0\n");

    let denom = (n - 1) as f32;
    for b_i in 0..n {
        let bf = b_i as f32 / denom;
        for g_i in 0..n {
            let gf = g_i as f32 / denom;
            for r_i in 0..n {
                let rf = r_i as f32 / denom;
                let [ro, go, bo] = evaluate_rgb([rf, gf, bf], s, custom_lut);
                let _ = writeln!(out, "{ro:.6} {go:.6} {bo:.6}");
            }
        }
    }
    out
}

pub fn write_cube_file(
    path: &Path,
    s: &ColorGradeSettings,
    custom_lut: Option<&CubeLut3D>,
    size: usize,
) -> AppResult<()> {
    let text = bake_cube_string(s, custom_lut, size);
    crate::storage::write_file_atomic(path, &text)
}

pub fn resample_lut_rgb_base64(lut: &CubeLut3D, n: usize) -> String {
    let dim = n.clamp(2, 65);
    let mut buf = Vec::with_capacity(dim * dim * dim * 3);
    let denom = (dim - 1) as f32;
    for b_i in 0..dim {
        let bf = b_i as f32 / denom;
        for g_i in 0..dim {
            let gf = g_i as f32 / denom;
            for r_i in 0..dim {
                let rf = r_i as f32 / denom;
                let [ro, go, bo] = lut.sample([rf, gf, bf]);
                buf.push((ro.clamp(0.0, 1.0) * 255.0).round() as u8);
                buf.push((go.clamp(0.0, 1.0) * 255.0).round() as u8);
                buf.push((bo.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
    }
    STANDARD.encode(buf)
}

pub fn resample_lut_rgb33_base64(lut: &CubeLut3D) -> String {
    resample_lut_rgb_base64(lut, 33)
}

pub fn resample_lut_rgb17_base64(lut: &CubeLut3D) -> String {
    resample_lut_rgb_base64(lut, 17)
}

/// Bakes the active 7-stage color grade pipeline into a 33x33x33 trilinear LUT
/// so CPU PNG grading evaluates one fast lookup per pixel instead of per-pixel powf().
pub fn bake_grade_lut33(s: &ColorGradeSettings, custom_lut: Option<&CubeLut3D>) -> CubeLut3D {
    const N: usize = 33;
    let denom = (N - 1) as f32;
    let mut data = Vec::with_capacity(N * N * N);
    for b_i in 0..N {
        let bf = b_i as f32 / denom;
        for g_i in 0..N {
            let gf = g_i as f32 / denom;
            for r_i in 0..N {
                let rf = r_i as f32 / denom;
                data.push(evaluate_rgb([rf, gf, bf], s, custom_lut));
            }
        }
    }
    CubeLut3D {
        title: "Baked Grade 33".to_string(),
        size: N,
        domain_min: [0.0, 0.0, 0.0],
        domain_max: [1.0, 1.0, 1.0],
        data,
    }
}

/// Encodes an RGBA8 pixel buffer into `png`, `jpeg`, or `webp`.
pub fn encode_image_with_format(
    rgba: &[u8],
    width: u32,
    height: u32,
    format: &str,
    quality: u8,
) -> AppResult<Vec<u8>> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| AppError::Message("Image dimensions overflow buffer size.".to_string()))?;
    if rgba.len() < expected {
        return Err(AppError::Message(format!(
            "Image RGBA buffer too short: expected {expected} bytes, got {}.",
            rgba.len()
        )));
    }
    let slice = &rgba[..expected];
    let q = quality.clamp(1, 100);
    match format.trim().to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => {
            let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
            for px in slice.as_chunks::<4>().0 {
                rgb.push(px[0]);
                rgb.push(px[1]);
                rgb.push(px[2]);
            }
            let mut out = Vec::new();
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q);
            enc.encode(&rgb, width, height, image::ExtendedColorType::Rgb8)
                .map_err(|e| AppError::Message(format!("JPEG encode failed: {e}")))?;
            Ok(out)
        }
        "webp" => {
            let mut out = Vec::new();
            let enc = image::codecs::webp::WebPEncoder::new_lossless(&mut out);
            enc.encode(slice, width, height, image::ExtendedColorType::Rgba8)
                .map_err(|e| AppError::Message(format!("WebP encode failed: {e}")))?;
            Ok(out)
        }
        _ => {
            let mut out = Vec::with_capacity(expected / 2);
            let mut enc = png::Encoder::new(&mut out, width, height);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc
                .write_header()
                .map_err(|e| AppError::Message(format!("PNG encode header failed: {e}")))?;
            writer
                .write_image_data(slice)
                .map_err(|e| AppError::Message(format!("PNG encode failed: {e}")))?;
            drop(writer);
            Ok(out)
        }
    }
}

/// Re-encodes an 8-bit PNG while attaching `Software` and optional preset `Description` `tEXt` metadata.
pub fn encode_png_with_metadata(
    png_bytes: &[u8],
    software: &str,
    preset_note: &str,
) -> AppResult<Vec<u8>> {
    let decoder = png::Decoder::new_with_limits(
        Cursor::new(png_bytes),
        png::Limits {
            bytes: crate::storage::MAX_PHOTO_PNG_BYTES,
        },
    );
    let mut reader = decoder
        .read_info()
        .map_err(|e| AppError::Message(format!("PNG decode header failed: {e}")))?;
    let hdr = reader.info();
    let out_size = reader.output_buffer_size();
    crate::storage::validate_png_bounds(
        hdr.width,
        hdr.height,
        out_size,
        crate::storage::MAX_PHOTO_PNG_DIM,
        crate::storage::MAX_PHOTO_PNG_BYTES,
        "photo",
    )
    .map_err(AppError::Message)?;
    let mut raw = vec![0u8; out_size];
    let info = reader
        .next_frame(&mut raw)
        .map_err(|e| AppError::Message(format!("PNG decode frame failed: {e}")))?;
    let slice = &raw[..info.buffer_size()];

    let mut out = Vec::with_capacity(png_bytes.len() + 128);
    {
        let mut enc = png::Encoder::new(&mut out, info.width, info.height);
        enc.set_color(info.color_type);
        enc.set_depth(info.bit_depth);
        let _ = enc.add_text_chunk("Software".to_string(), software.to_string());
        if !preset_note.trim().is_empty() {
            let _ = enc.add_text_chunk("Description".to_string(), preset_note.trim().to_string());
        }
        let mut writer = enc
            .write_header()
            .map_err(|e| AppError::Message(format!("PNG encode header failed: {e}")))?;
        writer
            .write_image_data(slice)
            .map_err(|e| AppError::Message(format!("PNG encode failed: {e}")))?;
    }
    Ok(out)
}

pub fn apply_grade_to_png_bytes(
    png_bytes: &[u8],
    s: &ColorGradeSettings,
    custom_lut: Option<&CubeLut3D>,
) -> AppResult<Vec<u8>> {
    let decoder = png::Decoder::new_with_limits(
        Cursor::new(png_bytes),
        png::Limits {
            bytes: crate::storage::MAX_PHOTO_PNG_BYTES,
        },
    );
    let mut reader = decoder
        .read_info()
        .map_err(|e| AppError::Message(format!("PNG decode header failed: {e}")))?;
    let hdr = reader.info();
    let out_size = reader.output_buffer_size();
    crate::storage::validate_png_bounds(
        hdr.width,
        hdr.height,
        out_size,
        crate::storage::MAX_PHOTO_PNG_DIM,
        crate::storage::MAX_PHOTO_PNG_BYTES,
        "photo",
    )
    .map_err(AppError::Message)?;
    let mut raw = vec![0u8; out_size];
    let info = reader
        .next_frame(&mut raw)
        .map_err(|e| AppError::Message(format!("PNG decode frame failed: {e}")))?;
    let slice = &mut raw[..info.buffer_size()];

    let stride = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        _ => return Ok(png_bytes.to_vec()),
    };

    if info.bit_depth != png::BitDepth::Eight {
        return Ok(png_bytes.to_vec());
    }

    let baked = bake_grade_lut33(s, custom_lut);
    let row_bytes = (info.width as usize).saturating_mul(stride);
    if row_bytes > 0 {
        slice.par_chunks_mut(row_bytes).for_each(|row| {
            for px in row.chunks_exact_mut(stride) {
                let rgb = [
                    f32::from(px[0]) / 255.0,
                    f32::from(px[1]) / 255.0,
                    f32::from(px[2]) / 255.0,
                ];
                let out = baked.sample(rgb);
                px[0] = (out[0].clamp(0.0, 1.0) * 255.0).round() as u8;
                px[1] = (out[1].clamp(0.0, 1.0) * 255.0).round() as u8;
                px[2] = (out[2].clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        });
    }

    let mut out_bytes = Vec::with_capacity(png_bytes.len());
    {
        let mut enc = png::Encoder::new(&mut out_bytes, info.width, info.height);
        enc.set_color(info.color_type);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc
            .write_header()
            .map_err(|e| AppError::Message(format!("PNG encode header failed: {e}")))?;
        writer
            .write_image_data(slice)
            .map_err(|e| AppError::Message(format!("PNG encode failed: {e}")))?;
    }
    Ok(out_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps
    }

    #[test]
    fn neutral_grade_is_identity() {
        let s = ColorGradeSettings::default();
        assert!(s.is_neutral());
        assert!(!s.is_active());
        let src = [0.18, 0.45, 0.78];
        let dst = evaluate_rgb(src, &s, None);
        assert!(approx_eq(src[0], dst[0], 1e-4));
        assert!(approx_eq(src[1], dst[1], 1e-4));
        assert!(approx_eq(src[2], dst[2], 1e-4));
    }

    #[test]
    fn exposure_temperature_and_saturation_behave_as_expected() {
        let base = [0.25, 0.25, 0.25];
        let exp = ColorGradeSettings {
            pro_mode_enabled: true,
            exposure: 1.0,
            ..ColorGradeSettings::default()
        };
        let bright = evaluate_rgb(base, &exp, None);
        assert!(approx_eq(bright[0], 0.5, 1e-3));

        let warm = ColorGradeSettings {
            pro_mode_enabled: true,
            temperature: 0.6,
            ..ColorGradeSettings::default()
        };
        let w = evaluate_rgb([0.5, 0.5, 0.5], &warm, None);
        assert!(w[0] > w[2]);

        let desat = ColorGradeSettings {
            pro_mode_enabled: true,
            saturation: -1.0,
            ..ColorGradeSettings::default()
        };
        let d = evaluate_rgb([0.8, 0.2, 0.3], &desat, None);
        assert!(approx_eq(d[0], d[1], 1e-3));
        assert!(approx_eq(d[1], d[2], 1e-3));
    }

    #[test]
    fn cube_parse_sample_and_bake_round_trip() {
        let grade = ColorGradeSettings {
            pro_mode_enabled: true,
            lut_preset: "warm-film".to_string(),
            exposure: 0.25,
            ..ColorGradeSettings::default()
        };
        let cube_text = bake_cube_string(&grade, None, 5);
        let parsed = parse_cube_str(&cube_text).unwrap();
        assert_eq!(parsed.size, 5);
        assert_eq!(parsed.data.len(), 125);

        let direct = evaluate_rgb([0.5, 0.5, 0.5], &grade, None);
        let sampled = parsed.sample([0.5, 0.5, 0.5]);
        assert!(approx_eq(direct[0], sampled[0], 0.03));
        assert!(approx_eq(direct[1], sampled[1], 0.03));
        assert!(approx_eq(direct[2], sampled[2], 0.03));
    }

    #[test]
    fn resample_lut_rgb17_base64_has_exact_byte_length() {
        let cube =
            parse_cube_str(&bake_cube_string(&ColorGradeSettings::default(), None, 3)).unwrap();
        let b64 = resample_lut_rgb17_base64(&cube);
        let raw = STANDARD.decode(b64).unwrap();
        assert_eq!(raw.len(), 17 * 17 * 17 * 3);
    }

    #[test]
    fn apply_grade_to_png_preserves_alpha_and_grades_rgb() {
        let mut src_png = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut src_png, 2, 1);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer
                .write_image_data(&[100, 100, 100, 200, 200, 50, 50, 128])
                .unwrap();
        }

        let grade = ColorGradeSettings {
            pro_mode_enabled: true,
            lut_preset: "bw-silver".to_string(),
            lut_intensity: 1.0,
            ..ColorGradeSettings::default()
        };
        let graded_png = apply_grade_to_png_bytes(&src_png, &grade, None).unwrap();
        let mut dec = png::Decoder::new(Cursor::new(graded_png))
            .read_info()
            .unwrap();
        let mut buf = vec![0u8; dec.output_buffer_size()];
        let info = dec.next_frame(&mut buf).unwrap();
        assert_eq!(info.width, 2);
        assert_eq!(info.height, 1);
        assert_eq!(buf[3], 200);
        assert_eq!(buf[7], 128);
        assert_eq!(buf[4], buf[5]);
        assert_eq!(buf[5], buf[6]);
    }

    #[test]
    fn parse_cube_rejects_oversize_dim_non_finite_extremes_and_bad_domain() {
        let too_large = "LUT_3D_SIZE 66\n0 0 0\n";
        assert!(parse_cube_str(too_large).is_err());

        let legacy_128 = "LUT_3D_SIZE 128\n0 0 0\n";
        assert!(parse_cube_str(legacy_128).is_err());

        let nan_entry = "LUT_3D_SIZE 2\nNaN 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n";
        assert!(parse_cube_str(nan_entry).is_err());

        let inf_entry = "LUT_3D_SIZE 2\ninf 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n";
        assert!(parse_cube_str(inf_entry).is_err());

        let extreme = "LUT_3D_SIZE 2\n99.0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n";
        assert!(parse_cube_str(extreme).is_err());

        let bad_domain = "LUT_3D_SIZE 2\nDOMAIN_MIN 1.0 0.0 0.0\nDOMAIN_MAX 0.5 1.0 1.0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n0 0 0\n";
        assert!(parse_cube_str(bad_domain).is_err());
    }

    #[test]
    fn parse_cube_supports_1d_lut_and_input_range() {
        let cube_1d = "TITLE \"Gamma 1D\"\nLUT_1D_SIZE 4\nLUT_1D_INPUT_RANGE 0.0 1.0\n0.0 0.0 0.0\n0.25 0.30 0.35\n0.60 0.65 0.70\n1.0 1.0 1.0\n";
        let lut = parse_cube_str(cube_1d).unwrap();
        assert_eq!(lut.size, 33);
        assert_eq!(lut.data.len(), 33 * 33 * 33);
        let mid = lut.sample([0.5, 0.5, 0.5]);
        assert!(mid[0] > 0.40 && mid[0] < 0.45);
        assert!(mid[1] > mid[0] && mid[2] > mid[1]);

        let cube_range = "LUT_3D_SIZE 2\nLUT_3D_INPUT_RANGE 0.0 2.0\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
        let lut_r = parse_cube_str(cube_range).unwrap();
        assert_eq!(lut_r.domain_max, [2.0, 2.0, 2.0]);
        let s = lut_r.sample([1.0, 0.0, 0.0]);
        assert!(approx_eq(s[0], 0.5, 1e-4));
    }

    #[test]
    fn resample_lut_rgb33_base64_has_exact_byte_length() {
        let cube =
            parse_cube_str(&bake_cube_string(&ColorGradeSettings::default(), None, 3)).unwrap();
        let b64 = resample_lut_rgb33_base64(&cube);
        let raw = STANDARD.decode(b64).unwrap();
        assert_eq!(raw.len(), 33 * 33 * 33 * 3);
    }

    #[test]
    fn encode_image_with_format_outputs_valid_png_jpeg_and_webp() {
        let rgba = [
            255u8, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let png = encode_image_with_format(&rgba, 2, 2, "png", 92).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));

        let jpg = encode_image_with_format(&rgba, 2, 2, "jpeg", 90).unwrap();
        assert!(jpg.starts_with(&[0xFF, 0xD8, 0xFF]));

        let webp = encode_image_with_format(&rgba, 2, 2, "webp", 90).unwrap();
        assert!(webp.starts_with(b"RIFF") && &webp[8..12] == b"WEBP");
    }

    #[test]
    fn grade_matches_shared_golden_vectors() {
        #[derive(serde::Deserialize)]
        struct GoldenCase {
            name: String,
            settings: ColorGradeSettings,
            samples: Vec<([f32; 3], [f32; 3])>,
        }
        let raw = include_str!("../tests/grade_golden.json");
        let cases: Vec<GoldenCase> = serde_json::from_str(raw).unwrap();
        assert!(!cases.is_empty());
        let tol = 1.0 / 255.0;
        for case in cases {
            assert_eq!(case.samples.len(), 64, "case {}", case.name);
            for (input, expected) in case.samples {
                let got = evaluate_rgb(input, &case.settings, None);
                for ch in 0..3 {
                    let delta = (got[ch] - expected[ch]).abs();
                    assert!(
                        delta < tol,
                        "case {} input {:?} ch {ch}: rust={} golden={} delta={delta}",
                        case.name,
                        input,
                        got[ch],
                        expected[ch]
                    );
                }
            }
        }
    }
}
