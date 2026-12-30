use crate::error::{AppError, AppResult};
use crate::models::ColorGradeSettings;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rayon::prelude::*;
use std::fmt::Write as _;
use std::fs;
use std::io::Cursor;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

pub const MAX_CUBE_FILE_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_LUT_DIM: usize = 65;

const MAX_PHOTO_PNG_DIM: u32 = 16_384;
const MAX_PHOTO_PNG_BYTES: usize = 256 * 1024 * 1024;
const PNG_SIGNATURE: [u8; 8] = *b"\x89PNG\r\n\x1a\n";
const BAKED_LUT33_CACHE_CAPACITY: usize = 8;

const PNG_CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            if (c & 1) != 0 {
                c = 0xedb8_8320 ^ (c >> 1);
            } else {
                c >>= 1;
            }
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

const DIGIT_PAIRS: &[u8; 200] = b"00010203040506070809\
10111213141516171819\
20212223242526272829\
30313233343536373839\
40414243444546474849\
50515253545556575859\
60616263646566676869\
70717273747576777879\
80818283848586878889\
90919293949596979899";

#[derive(Debug, Clone)]
pub struct CubeLut3D {
    pub title: String,
    pub size: usize,
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
    pub data: Vec<[f32; 3]>,
}

impl CubeLut3D {
    #[inline]
    pub fn is_unit_domain(&self) -> bool {
        self.domain_min == [0.0, 0.0, 0.0] && self.domain_max == [1.0, 1.0, 1.0]
    }

    #[inline]
    pub fn sample(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n = self.size;
        let expected = n.saturating_mul(n).saturating_mul(n);
        if n < 2 || self.data.len() < expected {
            return rgb;
        }
        let max_idx = (n - 1) as f32;
        let (rx, gy, bz) = if self.is_unit_domain() {
            (
                rgb[0].clamp(0.0, 1.0) * max_idx,
                rgb[1].clamp(0.0, 1.0) * max_idx,
                rgb[2].clamp(0.0, 1.0) * max_idx,
            )
        } else {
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
            (
                norm(rgb[0], 0) * max_idx,
                norm(rgb[1], 1) * max_idx,
                norm(rgb[2], 2) * max_idx,
            )
        };

        let last = n - 1;
        let r0 = (rx as usize).min(last);
        let g0 = (gy as usize).min(last);
        let b0 = (bz as usize).min(last);
        let r1 = (r0 + 1).min(last);
        let g1 = (g0 + 1).min(last);
        let b1 = (b0 + 1).min(last);

        let fr = rx - r0 as f32;
        let fg = gy - g0 as f32;
        let fb = bz - b0 as f32;

        let data = &self.data[..expected];
        let b0_n = b0 * n;
        let b1_n = b1 * n;
        let i00 = (b0_n + g0) * n;
        let i10 = (b0_n + g1) * n;
        let i01 = (b1_n + g0) * n;
        let i11 = (b1_n + g1) * n;

        let c00 = lerp3(data[i00 + r0], data[i00 + r1], fr);
        let c10 = lerp3(data[i10 + r0], data[i10 + r1], fr);
        let c01 = lerp3(data[i01 + r0], data[i01 + r1], fr);
        let c11 = lerp3(data[i11 + r0], data[i11 + r1], fr);

        let c0 = lerp3(c00, c10, fg);
        let c1 = lerp3(c01, c11, fg);
        lerp3(c0, c1, fb)
    }
}

#[inline(always)]
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[inline]
fn starts_with_ignore_ascii_case(s: &str, prefix: &str) -> bool {
    s.as_bytes()
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
}

#[inline]
fn trim_ascii_bytes(mut bytes: &[u8]) -> &[u8] {
    while let Some(&first) = bytes.first() {
        if first.is_ascii_whitespace() {
            bytes = &bytes[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = bytes.last() {
        if last.is_ascii_whitespace() {
            bytes = &bytes[..bytes.len() - 1];
        } else {
            break;
        }
    }
    bytes
}

/// Fast exact decimal float parser for standard `.cube` LUT entries (`[-+]?digits(.digits)?`
/// with up to 9 significant digits), falling back to `str::parse::<f32>()` for exponents,
/// longer precision strings, `NaN`, `inf`, or invalid tokens.
#[inline]
fn parse_cube_f32_bytes(bytes: &[u8]) -> Result<f32, std::num::ParseFloatError> {
    let fallback = || -> Result<f32, std::num::ParseFloatError> {
        match std::str::from_utf8(bytes) {
            Ok(s) => s.parse::<f32>(),
            Err(_) => "".parse::<f32>(),
        }
    };
    if bytes.is_empty() || bytes.len() > 14 {
        return fallback();
    }
    let mut i = 0usize;
    let neg = match bytes[0] {
        b'-' => {
            i = 1;
            true
        }
        b'+' => {
            i = 1;
            false
        }
        _ => false,
    };
    if i >= bytes.len() {
        return fallback();
    }
    let mut mantissa: u64 = 0;
    let mut digits: u32 = 0;
    let mut frac_digits: u32 = 0;
    let mut seen_dot = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_digit() {
            mantissa = mantissa * 10 + u64::from(b - b'0');
            digits += 1;
            if seen_dot {
                frac_digits += 1;
            }
            if digits > 9 {
                return fallback();
            }
        } else if b == b'.' && !seen_dot {
            seen_dot = true;
        } else {
            return fallback();
        }
        i += 1;
    }
    if digits == 0 {
        return fallback();
    }
    const INV_POW10: [f64; 10] = [1.0, 1e-1, 1e-2, 1e-3, 1e-4, 1e-5, 1e-6, 1e-7, 1e-8, 1e-9];
    let val = (mantissa as f64) * INV_POW10[frac_digits as usize];
    Ok(if neg { -(val as f32) } else { val as f32 })
}

#[inline]
fn parse_cube_f32(s: &str) -> Result<f32, std::num::ParseFloatError> {
    parse_cube_f32_bytes(s.as_bytes())
}

/// Scans the next ASCII-whitespace-delimited token from `bytes` starting at `*pos`.
#[inline]
fn next_ascii_token<'a>(bytes: &'a [u8], pos: &mut usize) -> Option<&'a [u8]> {
    let len = bytes.len();
    let mut i = *pos;
    while i < len && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= len {
        *pos = len;
        return None;
    }
    let start = i;
    while i < len && !bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    *pos = i;
    Some(&bytes[start..i])
}

#[inline]
fn validate_cube_rgb(r: f32, g: f32, b: f32) -> AppResult<[f32; 3]> {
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
    Ok([r, g, b])
}

enum ParallelChunkResult {
    Entries(Vec<[f32; 3]>),
    NeedsSequential,
    Error(AppError),
}

/// Single-pass inline decimal float scanner for numeric `.cube` lines (`0.123456 0.234567 0.345678\n`).
/// Returns `Some(val)` on fast-path simple decimal (`<= 9` digits), or `None` to fall back.
#[inline(always)]
fn scan_simple_f32(chunk: &[u8], pos: &mut usize) -> Option<f32> {
    let len = chunk.len();
    let mut i = *pos;
    while i < len && (chunk[i] == b' ' || chunk[i] == b'\t') {
        i += 1;
    }
    if i >= len {
        return None;
    }
    let neg = match chunk[i] {
        b'-' => {
            i += 1;
            true
        }
        b'+' => {
            i += 1;
            false
        }
        _ => false,
    };
    let mut mantissa: u64 = 0;
    let mut digits: u32 = 0;
    let mut frac_digits: u32 = 0;
    let mut seen_dot = false;
    while i < len {
        let b = chunk[i];
        let d = b.wrapping_sub(b'0');
        if d <= 9 {
            mantissa = mantissa * 10 + u64::from(d);
            digits += 1;
            if seen_dot {
                frac_digits += 1;
            }
            if digits > 9 {
                return None;
            }
        } else if b == b'.' && !seen_dot {
            seen_dot = true;
        } else if b == b' ' || b == b'\t' || b == b'\r' || b == b'\n' {
            break;
        } else {
            return None;
        }
        i += 1;
    }
    if digits == 0 {
        return None;
    }
    *pos = i;
    const INV_POW10: [f64; 10] = [1.0, 1e-1, 1e-2, 1e-3, 1e-4, 1e-5, 1e-6, 1e-7, 1e-8, 1e-9];
    let val = (mantissa as f64) * INV_POW10[frac_digits as usize];
    Some(if neg { -(val as f32) } else { val as f32 })
}

fn parse_cube_data_chunk(chunk: &[u8]) -> ParallelChunkResult {
    let mut out = Vec::with_capacity(chunk.len() / 26 + 16);
    let len = chunk.len();
    let mut i = 0usize;

    while i < len {
        // Skip horizontal whitespace and empty lines.
        while i < len
            && (chunk[i] == b' ' || chunk[i] == b'\t' || chunk[i] == b'\r' || chunk[i] == b'\n')
        {
            i += 1;
        }
        if i >= len {
            break;
        }
        let first = chunk[i];
        if first == b'#' {
            while i < len && chunk[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // Single-pass fast path for standard numeric lines.
        if matches!(first, b'0'..=b'9' | b'-' | b'+' | b'.') {
            let mut p = i;
            if let (Some(r), Some(g), Some(b)) = (
                scan_simple_f32(chunk, &mut p),
                scan_simple_f32(chunk, &mut p),
                scan_simple_f32(chunk, &mut p),
            ) {
                // Advance to end of line.
                while p < len && chunk[p] != b'\n' {
                    p += 1;
                }
                i = p;
                match validate_cube_rgb(r, g, b) {
                    Ok(rgb) => out.push(rgb),
                    Err(e) => return ParallelChunkResult::Error(e),
                }
                continue;
            }
        }

        // Fallback for comments, exponents, NaN/inf, long decimals, or late headers.
        let line_start = i;
        while i < len && chunk[i] != b'\n' {
            i += 1;
        }
        let trimmed = trim_ascii_bytes(&chunk[line_start..i]);
        let Some(&line_first) = trimmed.first() else {
            continue;
        };
        if !matches!(line_first, b'0'..=b'9' | b'-' | b'+' | b'.') {
            if let Ok(line_str) = std::str::from_utf8(trimmed) {
                if starts_with_ignore_ascii_case(line_str, "TITLE")
                    || starts_with_ignore_ascii_case(line_str, "LUT_")
                    || starts_with_ignore_ascii_case(line_str, "DOMAIN_")
                {
                    return ParallelChunkResult::NeedsSequential;
                }
            }
        }
        let mut pos = 0usize;
        let (Some(rs), Some(gs), Some(bs)) = (
            next_ascii_token(trimmed, &mut pos),
            next_ascii_token(trimmed, &mut pos),
            next_ascii_token(trimmed, &mut pos),
        ) else {
            continue;
        };
        if let (Ok(r), Ok(g), Ok(b)) = (
            parse_cube_f32_bytes(rs),
            parse_cube_f32_bytes(gs),
            parse_cube_f32_bytes(bs),
        ) {
            match validate_cube_rgb(r, g, b) {
                Ok(rgb) => out.push(rgb),
                Err(e) => return ParallelChunkResult::Error(e),
            }
        }
    }
    ParallelChunkResult::Entries(out)
}

fn try_parse_cube_data_parallel(
    rest: &[u8],
    max_entries: usize,
) -> Option<AppResult<Vec<[f32; 3]>>> {
    // Split `rest` along '\n' boundaries into ~16 balanced chunks for rayon.
    const TARGET_CHUNKS: usize = 16;
    let approx_chunk = (rest.len() / TARGET_CHUNKS).max(32 * 1024);
    let mut slices: Vec<&[u8]> = Vec::with_capacity(TARGET_CHUNKS + 1);
    let mut start = 0usize;
    while start < rest.len() {
        let mut end = (start + approx_chunk).min(rest.len());
        if end < rest.len() {
            if let Some(rel) = rest[end..].iter().position(|&b| b == b'\n') {
                end += rel + 1;
            } else {
                end = rest.len();
            }
        }
        slices.push(&rest[start..end]);
        start = end;
    }

    let results: Vec<ParallelChunkResult> = slices
        .par_iter()
        .map(|chunk| parse_cube_data_chunk(chunk))
        .collect();

    let mut total = 0usize;
    for res in &results {
        match res {
            ParallelChunkResult::Entries(v) => total += v.len(),
            ParallelChunkResult::NeedsSequential => return None,
            ParallelChunkResult::Error(_) => {}
        }
    }
    for res in &results {
        if let ParallelChunkResult::Error(e) = res {
            return Some(Err(AppError::Message(e.to_string())));
        }
    }
    if total > max_entries {
        return Some(Err(AppError::Message(format!(
            ".cube LUT exceeds maximum supported entry count ({max_entries})."
        ))));
    }
    let mut combined = Vec::with_capacity(total);
    for res in results {
        if let ParallelChunkResult::Entries(v) = res {
            combined.extend_from_slice(&v);
        }
    }
    Some(Ok(combined))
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

    let raw_bytes = raw.as_bytes();
    let mut cursor = 0usize;
    let mut tried_parallel = false;

    while cursor < raw_bytes.len() {
        let line_start = cursor;
        let line_end = match raw_bytes[cursor..].iter().position(|&b| b == b'\n') {
            Some(rel) => {
                let end = cursor + rel;
                cursor = end + 1;
                end
            }
            None => {
                cursor = raw_bytes.len();
                raw_bytes.len()
            }
        };
        let trimmed_bytes = trim_ascii_bytes(&raw_bytes[line_start..line_end]);
        let Some(&first) = trimmed_bytes.first() else {
            continue;
        };
        if first == b'#' {
            continue;
        }

        // Fast-path: once LUT_3D_SIZE is parsed and we reach the numeric data body of a large
        // .cube file, parse all remaining data lines across rayon worker threads.
        if !tried_parallel
            && size.is_some()
            && size_1d.is_none()
            && data.is_empty()
            && matches!(first, b'0'..=b'9' | b'-' | b'+' | b'.')
            && raw_bytes.len() - line_start >= 64 * 1024
        {
            tried_parallel = true;
            if let Some(par_res) =
                try_parse_cube_data_parallel(&raw_bytes[line_start..], max_entries)
            {
                data = par_res?;
                break;
            }
        }

        // Fast-path numeric RGB entry lines (99.99% of lines in a .cube file).
        if !matches!(first, b'0'..=b'9' | b'-' | b'+' | b'.') {
            let trimmed = std::str::from_utf8(trimmed_bytes).unwrap_or("");
            if starts_with_ignore_ascii_case(trimmed, "TITLE") {
                let rest = trimmed[5..].trim().trim_matches('"').trim();
                if !rest.is_empty() {
                    title = rest.to_string();
                }
                continue;
            }
            if starts_with_ignore_ascii_case(trimmed, "LUT_3D_SIZE") {
                let n_str = trimmed.split_ascii_whitespace().nth(1).unwrap_or("");
                let n: usize = n_str.parse().map_err(|_| {
                    AppError::Message(format!("Invalid LUT_3D_SIZE value: {n_str}"))
                })?;
                if !(2..=MAX_LUT_DIM).contains(&n) {
                    return Err(AppError::Message(format!(
                        "LUT_3D_SIZE out of supported range (2..={MAX_LUT_DIM}): {n}"
                    )));
                }
                size = Some(n);
                let target_cap = n * n * n;
                if data.capacity() < target_cap {
                    data.reserve_exact(target_cap.saturating_sub(data.len()));
                }
                continue;
            }
            if starts_with_ignore_ascii_case(trimmed, "LUT_1D_SIZE") {
                let n_str = trimmed.split_ascii_whitespace().nth(1).unwrap_or("");
                let n: usize = n_str.parse().map_err(|_| {
                    AppError::Message(format!("Invalid LUT_1D_SIZE value: {n_str}"))
                })?;
                if !(2..=65_536).contains(&n) {
                    return Err(AppError::Message(format!(
                        "LUT_1D_SIZE out of supported range (2..=65536): {n}"
                    )));
                }
                size_1d = Some(n);
                if data.capacity() < n {
                    data.reserve_exact(n.saturating_sub(data.len()));
                }
                continue;
            }
            if starts_with_ignore_ascii_case(trimmed, "DOMAIN_MIN") {
                let mut parts = trimmed.split_ascii_whitespace().skip(1);
                let (Some(s0), Some(s1), Some(s2)) = (parts.next(), parts.next(), parts.next())
                else {
                    return Err(AppError::Message(
                        "DOMAIN_MIN must contain exactly 3 numeric values.".to_string(),
                    ));
                };
                for (i, s) in [s0, s1, s2].iter().enumerate() {
                    let v = parse_cube_f32(s)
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
            if starts_with_ignore_ascii_case(trimmed, "DOMAIN_MAX") {
                let mut parts = trimmed.split_ascii_whitespace().skip(1);
                let (Some(s0), Some(s1), Some(s2)) = (parts.next(), parts.next(), parts.next())
                else {
                    return Err(AppError::Message(
                        "DOMAIN_MAX must contain exactly 3 numeric values.".to_string(),
                    ));
                };
                for (i, s) in [s0, s1, s2].iter().enumerate() {
                    let v = parse_cube_f32(s)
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
            if starts_with_ignore_ascii_case(trimmed, "LUT_3D_INPUT_RANGE")
                || starts_with_ignore_ascii_case(trimmed, "LUT_1D_INPUT_RANGE")
            {
                let mut parts = trimmed.split_ascii_whitespace().skip(1);
                if let (Some(s_lo), Some(s_hi)) = (parts.next(), parts.next()) {
                    if let (Ok(lo), Ok(hi)) = (parse_cube_f32(s_lo), parse_cube_f32(s_hi)) {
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
        }

        let mut pos = 0usize;
        let (Some(rs), Some(gs), Some(bs)) = (
            next_ascii_token(trimmed_bytes, &mut pos),
            next_ascii_token(trimmed_bytes, &mut pos),
            next_ascii_token(trimmed_bytes, &mut pos),
        ) else {
            continue;
        };
        if let (Ok(r), Ok(g), Ok(b)) = (
            parse_cube_f32_bytes(rs),
            parse_cube_f32_bytes(gs),
            parse_cube_f32_bytes(bs),
        ) {
            let rgb = validate_cube_rgb(r, g, b)?;
            if data.len() >= max_entries {
                return Err(AppError::Message(format!(
                    ".cube LUT exceeds maximum supported entry count ({max_entries})."
                )));
            }
            data.push(rgb);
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
        let mut r_lut = [0.0_f32; N3];
        let mut g_lut = [0.0_f32; N3];
        let mut b_lut = [0.0_f32; N3];
        for i in 0..N3 {
            let frac = i as f32 / denom;
            r_lut[i] = sample_1d(domain_min[0] + (domain_max[0] - domain_min[0]) * frac, 0);
            g_lut[i] = sample_1d(domain_min[1] + (domain_max[1] - domain_min[1]) * frac, 1);
            b_lut[i] = sample_1d(domain_min[2] + (domain_max[2] - domain_min[2]) * frac, 2);
        }
        let mut lut3d = Vec::with_capacity(N3 * N3 * N3);
        for &bo in &b_lut {
            for &go in &g_lut {
                for &ro in &r_lut {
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

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
enum PresetLook {
    None,
    StudioClean,
    WarmFilm,
    TealOrange,
    MoodyOled,
    CrispDaylight,
    BwSilver,
    Custom,
}

impl PresetLook {
    #[inline]
    fn from_preset_str(preset: &str) -> Self {
        let trimmed = preset.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
            Self::None
        } else if trimmed.eq_ignore_ascii_case("studio-clean") {
            Self::StudioClean
        } else if trimmed.eq_ignore_ascii_case("warm-film") {
            Self::WarmFilm
        } else if trimmed.eq_ignore_ascii_case("teal-orange") {
            Self::TealOrange
        } else if trimmed.eq_ignore_ascii_case("moody-oled") {
            Self::MoodyOled
        } else if trimmed.eq_ignore_ascii_case("crisp-daylight") {
            Self::CrispDaylight
        } else if trimmed.eq_ignore_ascii_case("bw-silver") {
            Self::BwSilver
        } else if trimmed.eq_ignore_ascii_case("custom") {
            Self::Custom
        } else {
            Self::None
        }
    }
}

/// Precomputed constant parameters for the 7-stage Pro Color Grade pipeline.
/// Eliminates per-pixel string allocations and bypasses neutral `powf()` stages.
#[derive(Copy, Clone, Debug)]
pub struct PreparedGrade<'a> {
    wb_scale: [f32; 3],
    lift: [f32; 3],
    gain_scale: [f32; 3],
    gamma_exp: [f32; 3],
    has_lift: bool,
    has_gain: bool,
    has_gamma: [bool; 3],
    shadows: f32,
    highlights: f32,
    has_shadows: bool,
    has_highlights: bool,
    contrast_mult: f32,
    has_contrast: bool,
    saturation: f32,
    vibrance: f32,
    has_saturation: bool,
    has_vibrance: bool,
    preset: PresetLook,
    lut_intensity: f32,
    has_preset: bool,
    custom_lut: Option<&'a CubeLut3D>,
    pow_luts: &'static GradePowLuts,
}

impl<'a> PreparedGrade<'a> {
    pub fn new(s: &ColorGradeSettings, custom_lut: Option<&'a CubeLut3D>) -> Self {
        let exp_mult = 2.0_f32.powf((s.exposure as f32).clamp(-2.0, 2.0));
        let temp = (s.temperature as f32).clamp(-1.0, 1.0);
        let tint = (s.tint as f32).clamp(-1.0, 1.0);
        let wb_scale = [
            exp_mult * (1.0 + temp * 0.22 + tint * 0.08),
            exp_mult * (1.0 - tint * 0.14),
            exp_mult * (1.0 - temp * 0.22 + tint * 0.08),
        ];

        let lift = [
            (s.lift_r as f32).clamp(-0.3, 0.3),
            (s.lift_g as f32).clamp(-0.3, 0.3),
            (s.lift_b as f32).clamp(-0.3, 0.3),
        ];
        let gain = [
            (s.gain_r as f32).clamp(-0.3, 0.3),
            (s.gain_g as f32).clamp(-0.3, 0.3),
            (s.gain_b as f32).clamp(-0.3, 0.3),
        ];
        let gamma = [
            (s.gamma_r as f32).clamp(-0.3, 0.3),
            (s.gamma_g as f32).clamp(-0.3, 0.3),
            (s.gamma_b as f32).clamp(-0.3, 0.3),
        ];
        let gain_scale = [1.0 + gain[0], 1.0 + gain[1], 1.0 + gain[2]];
        let gamma_exp = [
            1.0 / (1.0 + gamma[0]).max(0.25),
            1.0 / (1.0 + gamma[1]).max(0.25),
            1.0 / (1.0 + gamma[2]).max(0.25),
        ];
        let has_lift = lift[0] != 0.0 || lift[1] != 0.0 || lift[2] != 0.0;
        let has_gain = gain[0] != 0.0 || gain[1] != 0.0 || gain[2] != 0.0;
        let has_gamma = [gamma[0] != 0.0, gamma[1] != 0.0, gamma[2] != 0.0];

        let shadows = (s.shadows as f32).clamp(-1.0, 1.0);
        let highlights = (s.highlights as f32).clamp(-1.0, 1.0);
        let has_shadows = shadows != 0.0;
        let has_highlights = highlights != 0.0;

        let contrast = (s.contrast as f32).clamp(-1.0, 1.0);
        let contrast_mult = 1.0 + contrast * 0.85;
        let has_contrast = contrast != 0.0;

        let saturation = (s.saturation as f32).clamp(-1.0, 1.0);
        let vibrance = (s.vibrance as f32).clamp(-1.0, 1.0);
        let has_saturation = saturation != 0.0;
        let has_vibrance = vibrance != 0.0;

        let preset = PresetLook::from_preset_str(&s.lut_preset);
        let lut_intensity = (s.lut_intensity as f32).clamp(0.0, 1.0);
        let has_preset = lut_intensity > 0.001
            && preset != PresetLook::None
            && (preset != PresetLook::Custom || custom_lut.is_some());

        Self {
            wb_scale,
            lift,
            gain_scale,
            gamma_exp,
            has_lift,
            has_gain,
            has_gamma,
            shadows,
            highlights,
            has_shadows,
            has_highlights,
            contrast_mult,
            has_contrast,
            saturation,
            vibrance,
            has_saturation,
            has_vibrance,
            preset,
            lut_intensity,
            has_preset,
            custom_lut,
            pow_luts: grade_pow_luts(),
        }
    }

    #[inline]
    fn stage3_channel(&self, mut c: f32, ch: usize) -> f32 {
        c *= self.wb_scale[ch];
        if self.has_lift {
            let li = self.lift[ch];
            c += li * (1.0 - c.clamp(0.0, 1.0));
        }
        if self.has_gain {
            c *= self.gain_scale[ch];
        }
        let pos = c.max(0.0);
        if self.has_gamma[ch] {
            pos.powf(self.gamma_exp[ch])
        } else {
            pos
        }
    }

    #[inline]
    fn apply_preset_look(&self, rgb: [f32; 3]) -> [f32; 3] {
        let [mut r, mut g, mut b] = rgb;
        match self.preset {
            PresetLook::StudioClean => {
                r = ((r - 0.5) * 1.07 + 0.5) * 1.015;
                g = (g - 0.5) * 1.07 + 0.5;
                b = ((b - 0.5) * 1.07 + 0.5) * 0.99;
                let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                r = l + (r - l) * 1.08;
                g = l + (g - l) * 1.08;
                b = l + (b - l) * 1.08;
                [r, g, b]
            }
            PresetLook::WarmFilm => {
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
            PresetLook::TealOrange => {
                let luts = self.pow_luts;
                let l = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
                let sh = sample_pow_lut(&luts.pow16_sqrt, (1.0 - l).sqrt());
                let hi = sample_pow_lut(&luts.pow14_sqrt, l.sqrt());
                r += hi * 0.085 - sh * 0.055;
                g += hi * 0.015 + sh * 0.022;
                b += sh * 0.085 - hi * 0.075;
                r = (r - 0.5) * 1.12 + 0.5;
                g = (g - 0.5) * 1.12 + 0.5;
                b = (b - 0.5) * 1.12 + 0.5;
                [r, g, b]
            }
            PresetLook::MoodyOled => {
                let luts = self.pow_luts;
                r = sample_pow_lut(&luts.pow118_sqrt, r.clamp(0.0, 1.0).sqrt()) * 0.97;
                g = sample_pow_lut(&luts.pow116_sqrt, g.clamp(0.0, 1.0).sqrt()) * 0.98;
                b = sample_pow_lut(&luts.pow114_sqrt, b.clamp(0.0, 1.0).sqrt()) * 1.02;
                let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                r = (l + (r - l) * 0.84 - 0.5) * 1.15 + 0.5;
                g = (l + (g - l) * 0.84 - 0.5) * 1.15 + 0.5;
                b = (l + (b - l) * 0.84 - 0.5) * 1.15 + 0.5;
                [r, g, b]
            }
            PresetLook::CrispDaylight => {
                r = (r - 0.5) * 1.12 + 0.51;
                g = (g - 0.5) * 1.12 + 0.51;
                b = (b - 0.5) * 1.12 + 0.525;
                let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                r = l + (r - l) * 1.16;
                g = l + (g - l) * 1.16;
                b = l + (b - l) * 1.16;
                [r, g, b]
            }
            PresetLook::BwSilver => {
                let l = (0.299 * r + 0.587 * g + 0.114 * b).clamp(0.0, 1.0);
                let s = (l - 0.5) * 1.24 + 0.5;
                [s, s, s]
            }
            PresetLook::Custom => {
                if let Some(lut) = self.custom_lut {
                    lut.sample(rgb)
                } else {
                    [r, g, b]
                }
            }
            PresetLook::None => [r, g, b],
        }
    }

    #[inline]
    fn evaluate_from_stage4(&self, rgb: [f32; 3]) -> [f32; 3] {
        let [mut r, mut g, mut b] = rgb;

        // 4. Highlights & Shadows
        if self.has_shadows || self.has_highlights {
            let luts = self.pow_luts;
            let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
            let mut sh_mul = 1.0_f32;
            let mut add = 0.0_f32;
            if self.has_shadows {
                let sh_mask = sample_pow_lut(&luts.pow22, 1.0 - luma);
                sh_mul += self.shadows * 0.65 * sh_mask;
                add += self.shadows * 0.08 * sh_mask;
            }
            if self.has_highlights {
                let hi_mask = sample_pow_lut(&luts.pow22, luma);
                add += (self.highlights * 0.45 * hi_mask) * (1.0 - 0.35 * hi_mask);
            }
            r = r * sh_mul + add;
            g = g * sh_mul + add;
            b = b * sh_mul + add;
        }

        // 5. Contrast (pivot 0.5)
        if self.has_contrast {
            let m = self.contrast_mult;
            r = (r - 0.5) * m + 0.5;
            g = (g - 0.5) * m + 0.5;
            b = (b - 0.5) * m + 0.5;
        }

        // 6. Vibrance & Saturation
        if self.has_saturation || self.has_vibrance {
            let luma2 = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let factor = if self.has_vibrance {
                let max_c = r.max(g).max(b);
                let min_c = r.min(g).min(b);
                let sat_lvl = (max_c - min_c).clamp(0.0, 1.0);
                (1.0 + self.saturation + self.vibrance * (1.0 - sat_lvl) * 0.85).max(0.0)
            } else {
                (1.0 + self.saturation).max(0.0)
            };
            r = luma2 + (r - luma2) * factor;
            g = luma2 + (g - luma2) * factor;
            b = luma2 + (b - luma2) * factor;
        }

        // 7. LUT Preset blend
        if self.has_preset {
            let base = [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)];
            let lut_rgb = self.apply_preset_look(base);
            let intensity = self.lut_intensity;
            r = base[0] + (lut_rgb[0] - base[0]) * intensity;
            g = base[1] + (lut_rgb[1] - base[1]) * intensity;
            b = base[2] + (lut_rgb[2] - base[2]) * intensity;
        }

        // 8. Clamp to valid display range
        [r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)]
    }

    #[inline]
    pub fn evaluate(&self, rgb: [f32; 3]) -> [f32; 3] {
        self.evaluate_from_stage4([
            self.stage3_channel(rgb[0], 0),
            self.stage3_channel(rgb[1], 1),
            self.stage3_channel(rgb[2], 2),
        ])
    }
}

/// 1025-entry L1-cached linear-interpolation power tables on `[0.0, 1.0]`.
/// Using `u = sqrt(x)` for exponents `< 2.0` keeps `d^2/du^2` bounded at `0`,
/// guaranteeing max error `< 1e-6` across the entire `[0.0, 1.0]` interval.
#[derive(Debug)]
struct GradePowLuts {
    pow22: [f32; 1025],
    pow16_sqrt: [f32; 1025],
    pow14_sqrt: [f32; 1025],
    pow118_sqrt: [f32; 1025],
    pow116_sqrt: [f32; 1025],
    pow114_sqrt: [f32; 1025],
}

fn grade_pow_luts() -> &'static GradePowLuts {
    static LUTS: OnceLock<GradePowLuts> = OnceLock::new();
    LUTS.get_or_init(|| {
        let mut pow22 = [0.0_f32; 1025];
        let mut pow16_sqrt = [0.0_f32; 1025];
        let mut pow14_sqrt = [0.0_f32; 1025];
        let mut pow118_sqrt = [0.0_f32; 1025];
        let mut pow116_sqrt = [0.0_f32; 1025];
        let mut pow114_sqrt = [0.0_f32; 1025];
        for i in 0..=1024usize {
            let u = (i as f64) / 1024.0;
            pow22[i] = u.powf(2.2) as f32;
            pow16_sqrt[i] = u.powf(3.2) as f32;
            pow14_sqrt[i] = u.powf(2.8) as f32;
            pow118_sqrt[i] = u.powf(2.36) as f32;
            pow116_sqrt[i] = u.powf(2.32) as f32;
            pow114_sqrt[i] = u.powf(2.28) as f32;
        }
        GradePowLuts {
            pow22,
            pow16_sqrt,
            pow14_sqrt,
            pow118_sqrt,
            pow116_sqrt,
            pow114_sqrt,
        }
    })
}

#[inline(always)]
fn sample_pow_lut(table: &[f32; 1025], u: f32) -> f32 {
    let s = u.clamp(0.0, 1.0) * 1024.0;
    let idx = (s as usize).min(1023);
    let frac = s - idx as f32;
    table[idx] + (table[idx + 1] - table[idx]) * frac
}

/// Evaluates the exact 7-stage Pro Color Grade pipeline (mirrors the WebGL2 GLSL shader).
pub fn evaluate_rgb(
    rgb: [f32; 3],
    s: &ColorGradeSettings,
    custom_lut: Option<&CubeLut3D>,
) -> [f32; 3] {
    PreparedGrade::new(s, custom_lut).evaluate(rgb)
}

/// Formats a unit-range float `[0.0, 1.0]` as an exact 8-byte ASCII decimal (`0.dddddd` or `1.000000`)
/// matching `format!("{v:.6}")` using lossless `f64` scaling and branchless IEEE round-half-to-even.
#[inline]
fn write_unit_fixed6(dst: &mut [u8], v: f32) {
    let x = f64::from(v.clamp(0.0, 1.0)) * 1_000_000.0;
    let floor = x as u32;
    let frac = x - f64::from(floor);
    let scaled = if frac > 0.5 || (frac == 0.5 && (floor & 1) == 1) {
        floor + 1
    } else {
        floor
    };
    if scaled >= 1_000_000 {
        dst[..8].copy_from_slice(b"1.000000");
        return;
    }
    dst[0] = b'0';
    dst[1] = b'.';
    let hi = (scaled / 10_000) as usize;
    let rem = scaled - (hi as u32) * 10_000;
    let mid = (rem / 100) as usize;
    let lo = (rem - (mid as u32) * 100) as usize;
    dst[2] = DIGIT_PAIRS[hi * 2];
    dst[3] = DIGIT_PAIRS[hi * 2 + 1];
    dst[4] = DIGIT_PAIRS[mid * 2];
    dst[5] = DIGIT_PAIRS[mid * 2 + 1];
    dst[6] = DIGIT_PAIRS[lo * 2];
    dst[7] = DIGIT_PAIRS[lo * 2 + 1];
}

#[inline]
fn write_cube_line(dst: &mut [u8], rgb: [f32; 3]) {
    write_unit_fixed6(&mut dst[0..8], rgb[0]);
    dst[8] = b' ';
    write_unit_fixed6(&mut dst[9..17], rgb[1]);
    dst[17] = b' ';
    write_unit_fixed6(&mut dst[18..26], rgb[2]);
    dst[26] = b'\n';
}

pub fn bake_cube_string(
    s: &ColorGradeSettings,
    custom_lut: Option<&CubeLut3D>,
    size: usize,
) -> String {
    let n = size.clamp(2, MAX_LUT_DIM);
    let prepared = PreparedGrade::new(s, custom_lut);

    let mut header = String::with_capacity(128);
    header.push_str("TITLE \"Scrcpy Cam Studio Pro Grade\"\n");
    let _ = writeln!(header, "LUT_3D_SIZE {n}");
    header.push_str("DOMAIN_MIN 0.0 0.0 0.0\n");
    header.push_str("DOMAIN_MAX 1.0 1.0 1.0\n");

    let denom = (n - 1) as f32;
    let mut r_pre = [0.0_f32; MAX_LUT_DIM];
    let mut g_pre = [0.0_f32; MAX_LUT_DIM];
    let mut b_pre = [0.0_f32; MAX_LUT_DIM];
    for i in 0..n {
        let v = i as f32 / denom;
        r_pre[i] = prepared.stage3_channel(v, 0);
        g_pre[i] = prepared.stage3_channel(v, 1);
        b_pre[i] = prepared.stage3_channel(v, 2);
    }

    const LINE_BYTES: usize = 27;
    let slice_bytes = n * n * LINE_BYTES;
    let header_bytes = header.as_bytes();
    let mut bytes = vec![0u8; header_bytes.len() + n * slice_bytes];
    bytes[..header_bytes.len()].copy_from_slice(header_bytes);

    let r_slice = &r_pre[..n];
    let g_slice = &g_pre[..n];
    let b_slice = &b_pre[..n];

    bytes[header_bytes.len()..]
        .par_chunks_exact_mut(slice_bytes)
        .enumerate()
        .for_each(|(b_i, out_b)| {
            let bp = b_slice[b_i];
            let mut offset = 0usize;
            for &gp in g_slice {
                for &rp in r_slice {
                    let rgb = prepared.evaluate_from_stage4([rp, gp, bp]);
                    write_cube_line(&mut out_b[offset..offset + LINE_BYTES], rgb);
                    offset += LINE_BYTES;
                }
            }
        });

    String::from_utf8(bytes).unwrap_or_default()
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

#[inline(always)]
fn f32_to_u8_unit(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

pub fn resample_lut_rgb_base64(lut: &CubeLut3D, n: usize) -> String {
    let dim = n.clamp(2, MAX_LUT_DIM);
    let total_entries = dim * dim * dim;
    let mut buf = vec![0u8; total_entries * 3];

    let src_n = lut.size;
    let src_expected = src_n.saturating_mul(src_n).saturating_mul(src_n);

    // Direct fast path: matching dimensions and unit [0, 1] domain require zero interpolation.
    if src_n == dim && lut.is_unit_domain() && lut.data.len() >= total_entries {
        let src = &lut.data[..total_entries];
        let slice_entries = dim * dim;
        buf.par_chunks_exact_mut(slice_entries * 3)
            .zip(src.par_chunks_exact(slice_entries))
            .for_each(|(dst_slice, src_slice)| {
                for (dst, rgb) in dst_slice
                    .as_chunks_mut::<3>()
                    .0
                    .iter_mut()
                    .zip(src_slice.iter())
                {
                    dst[0] = f32_to_u8_unit(rgb[0]);
                    dst[1] = f32_to_u8_unit(rgb[1]);
                    dst[2] = f32_to_u8_unit(rgb[2]);
                }
            });
        return STANDARD.encode(&buf);
    }

    // Fallback identity if source LUT is malformed.
    if src_n < 2 || lut.data.len() < src_expected {
        let denom = (dim - 1) as f32;
        for b_i in 0..dim {
            let bo = f32_to_u8_unit(b_i as f32 / denom);
            for g_i in 0..dim {
                let go = f32_to_u8_unit(g_i as f32 / denom);
                for r_i in 0..dim {
                    let ro = f32_to_u8_unit(r_i as f32 / denom);
                    let idx = ((b_i * dim + g_i) * dim + r_i) * 3;
                    buf[idx] = ro;
                    buf[idx + 1] = go;
                    buf[idx + 2] = bo;
                }
            }
        }
        return STANDARD.encode(&buf);
    }

    // Precompute 1D axis index/weight tables for R, G, B and parallelize outer B slices.
    let denom = (dim - 1) as f32;
    let max_src = (src_n - 1) as f32;
    let last_src = src_n - 1;
    let build_axis = |ch: usize, stride: usize| -> [(usize, usize, f32); MAX_LUT_DIM] {
        let mut table = [(0usize, 0usize, 0.0_f32); MAX_LUT_DIM];
        let lo = lut.domain_min[ch];
        let hi = lut.domain_max[ch];
        let span = hi - lo;
        for (i, slot) in table.iter_mut().take(dim).enumerate() {
            let c = i as f32 / denom;
            let norm = if span.abs() < 1e-6 {
                0.0
            } else {
                ((c - lo) / span).clamp(0.0, 1.0)
            };
            let scaled = norm * max_src;
            let i0 = (scaled as usize).min(last_src);
            let i1 = (i0 + 1).min(last_src);
            let frac = scaled - i0 as f32;
            *slot = (i0 * stride, i1 * stride, frac);
        }
        table
    };

    let r_axis = build_axis(0, 1);
    let g_axis = build_axis(1, src_n);
    let b_axis = build_axis(2, src_n * src_n);
    let src_data = &lut.data[..src_expected];
    let slice_bytes = dim * dim * 3;

    buf.par_chunks_exact_mut(slice_bytes)
        .enumerate()
        .for_each(|(b_i, out_b)| {
            let (b0, b1, fb) = b_axis[b_i];
            let mut dst_iter = out_b.as_chunks_mut::<3>().0.iter_mut();
            for &(g0, g1, fg) in &g_axis[..dim] {
                let i00 = b0 + g0;
                let i10 = b0 + g1;
                let i01 = b1 + g0;
                let i11 = b1 + g1;
                for &(r0, r1, fr) in &r_axis[..dim] {
                    let c00 = lerp3(src_data[i00 + r0], src_data[i00 + r1], fr);
                    let c10 = lerp3(src_data[i10 + r0], src_data[i10 + r1], fr);
                    let c01 = lerp3(src_data[i01 + r0], src_data[i01 + r1], fr);
                    let c11 = lerp3(src_data[i11 + r0], src_data[i11 + r1], fr);
                    let c0 = lerp3(c00, c10, fg);
                    let c1 = lerp3(c01, c11, fg);
                    let out = lerp3(c0, c1, fb);
                    if let Some(dst) = dst_iter.next() {
                        dst[0] = f32_to_u8_unit(out[0]);
                        dst[1] = f32_to_u8_unit(out[1]);
                        dst[2] = f32_to_u8_unit(out[2]);
                    }
                }
            }
        });

    STANDARD.encode(&buf)
}

pub fn resample_lut_rgb33_base64(lut: &CubeLut3D) -> String {
    resample_lut_rgb_base64(lut, 33)
}

pub fn resample_lut_rgb17_base64(lut: &CubeLut3D) -> String {
    resample_lut_rgb_base64(lut, 17)
}

#[inline]
fn f32_canon_bits(v: f32) -> u32 {
    if v == 0.0 {
        0.0_f32.to_bits()
    } else {
        v.to_bits()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LutFingerprint {
    size: usize,
    domain_min: [u32; 3],
    domain_max: [u32; 3],
    hash1: u64,
    hash2: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct GradeCacheKey {
    preset: PresetLook,
    params: [u32; 18],
    lut_fp: Option<LutFingerprint>,
}

fn fingerprint_lut_data(data: &[[f32; 3]]) -> (u64, u64) {
    let mut h0: u64 = 0xcbf2_9ce4_8422_2325 ^ (data.len() as u64);
    let mut h1: u64 = 0x9e37_79b9_7f4a_7c15 ^ ((data.len() as u64).rotate_left(17));
    let mut h2: u64 = 0x517c_c1b7_2722_0a95 ^ ((data.len() as u64).rotate_left(31));
    let mut h3: u64 = 0x2545_f491_4f6c_dd1d ^ ((data.len() as u64).rotate_left(47));

    #[inline(always)]
    fn pack(rgb: [f32; 3]) -> u64 {
        let a = u64::from(f32_canon_bits(rgb[0])) | (u64::from(f32_canon_bits(rgb[1])) << 32);
        let b = u64::from(f32_canon_bits(rgb[2]));
        a ^ b.wrapping_mul(0x9e37_79b9_7f4a_7c15)
    }

    let (chunks, rem) = data.as_chunks::<4>();
    for c in chunks {
        h0 = (h0 ^ pack(c[0])).wrapping_mul(0x1000_0000_01b3);
        h1 = (h1 ^ pack(c[1])).wrapping_mul(0x1000_0000_01b3);
        h2 = (h2 ^ pack(c[2])).wrapping_mul(0x1000_0000_01b3);
        h3 = (h3 ^ pack(c[3])).wrapping_mul(0x1000_0000_01b3);
    }
    for &rgb in rem {
        h0 = (h0 ^ pack(rgb)).wrapping_mul(0x1000_0000_01b3);
    }
    let out1 = h0 ^ h2.rotate_left(23);
    let out2 = h1 ^ h3.rotate_left(37);
    (out1, out2)
}

impl GradeCacheKey {
    fn from_grade(s: &ColorGradeSettings, custom_lut: Option<&CubeLut3D>) -> Self {
        let preset = PresetLook::from_preset_str(&s.lut_preset);
        let lut_fp = if preset == PresetLook::Custom {
            custom_lut.map(|lut| {
                let (hash1, hash2) = fingerprint_lut_data(&lut.data);
                LutFingerprint {
                    size: lut.size,
                    domain_min: [
                        f32_canon_bits(lut.domain_min[0]),
                        f32_canon_bits(lut.domain_min[1]),
                        f32_canon_bits(lut.domain_min[2]),
                    ],
                    domain_max: [
                        f32_canon_bits(lut.domain_max[0]),
                        f32_canon_bits(lut.domain_max[1]),
                        f32_canon_bits(lut.domain_max[2]),
                    ],
                    hash1,
                    hash2,
                }
            })
        } else {
            None
        };
        Self {
            preset,
            params: [
                f32_canon_bits((s.lut_intensity as f32).clamp(0.0, 1.0)),
                f32_canon_bits((s.exposure as f32).clamp(-2.0, 2.0)),
                f32_canon_bits((s.contrast as f32).clamp(-1.0, 1.0)),
                f32_canon_bits((s.highlights as f32).clamp(-1.0, 1.0)),
                f32_canon_bits((s.shadows as f32).clamp(-1.0, 1.0)),
                f32_canon_bits((s.temperature as f32).clamp(-1.0, 1.0)),
                f32_canon_bits((s.tint as f32).clamp(-1.0, 1.0)),
                f32_canon_bits((s.saturation as f32).clamp(-1.0, 1.0)),
                f32_canon_bits((s.vibrance as f32).clamp(-1.0, 1.0)),
                f32_canon_bits((s.lift_r as f32).clamp(-0.3, 0.3)),
                f32_canon_bits((s.lift_g as f32).clamp(-0.3, 0.3)),
                f32_canon_bits((s.lift_b as f32).clamp(-0.3, 0.3)),
                f32_canon_bits((s.gamma_r as f32).clamp(-0.3, 0.3)),
                f32_canon_bits((s.gamma_g as f32).clamp(-0.3, 0.3)),
                f32_canon_bits((s.gamma_b as f32).clamp(-0.3, 0.3)),
                f32_canon_bits((s.gain_r as f32).clamp(-0.3, 0.3)),
                f32_canon_bits((s.gain_g as f32).clamp(-0.3, 0.3)),
                f32_canon_bits((s.gain_b as f32).clamp(-0.3, 0.3)),
            ],
            lut_fp,
        }
    }
}

struct BakedLut33Entry {
    lut: CubeLut3D,
    packed_u16: Vec<[u16; 3]>,
}

type BakedLut33Cache = Mutex<Vec<(GradeCacheKey, Arc<BakedLut33Entry>)>>;

fn pack_lut33_u16(lut: &CubeLut3D) -> Vec<[u16; 3]> {
    let mut packed = Vec::with_capacity(lut.data.len());
    for rgb in &lut.data {
        packed.push([
            (rgb[0].clamp(0.0, 1.0) * 65280.0 + 0.5) as u16,
            (rgb[1].clamp(0.0, 1.0) * 65280.0 + 0.5) as u16,
            (rgb[2].clamp(0.0, 1.0) * 65280.0 + 0.5) as u16,
        ]);
    }
    packed
}

fn baked_lut33_cache() -> &'static BakedLut33Cache {
    static CACHE: OnceLock<BakedLut33Cache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::with_capacity(BAKED_LUT33_CACHE_CAPACITY)))
}

/// Bakes the active 7-stage color grade pipeline into a 33x33x33 trilinear LUT without consulting the cache.
pub fn bake_grade_lut33_uncached(
    s: &ColorGradeSettings,
    custom_lut: Option<&CubeLut3D>,
) -> CubeLut3D {
    const N: usize = 33;
    let prepared = PreparedGrade::new(s, custom_lut);
    let denom = (N - 1) as f32;

    let mut r_pre = [0.0_f32; N];
    let mut g_pre = [0.0_f32; N];
    let mut b_pre = [0.0_f32; N];
    for i in 0..N {
        let v = i as f32 / denom;
        r_pre[i] = prepared.stage3_channel(v, 0);
        g_pre[i] = prepared.stage3_channel(v, 1);
        b_pre[i] = prepared.stage3_channel(v, 2);
    }

    let mut data = vec![[0.0_f32; 3]; N * N * N];
    data.par_chunks_exact_mut(N * N)
        .enumerate()
        .for_each(|(b_i, slice)| {
            let bp = b_pre[b_i];
            let mut idx = 0usize;
            for &gp in &g_pre {
                for &rp in &r_pre {
                    slice[idx] = prepared.evaluate_from_stage4([rp, gp, bp]);
                    idx += 1;
                }
            }
        });

    CubeLut3D {
        title: "Baked Grade 33".to_string(),
        size: N,
        domain_min: [0.0, 0.0, 0.0],
        domain_max: [1.0, 1.0, 1.0],
        data,
    }
}

fn bake_grade_lut33_cached_entry(
    s: &ColorGradeSettings,
    custom_lut: Option<&CubeLut3D>,
) -> Arc<BakedLut33Entry> {
    let key = GradeCacheKey::from_grade(s, custom_lut);
    {
        let mut guard = match baked_lut33_cache().lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(pos) = guard.iter().position(|(k, _)| k == &key) {
            let entry = guard.remove(pos);
            let arc = Arc::clone(&entry.1);
            guard.push(entry);
            return arc;
        }
    }

    let lut = bake_grade_lut33_uncached(s, custom_lut);
    let packed_u16 = pack_lut33_u16(&lut);
    let baked = Arc::new(BakedLut33Entry { lut, packed_u16 });
    let mut guard = match baked_lut33_cache().lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some(pos) = guard.iter().position(|(k, _)| k == &key) {
        let entry = guard.remove(pos);
        let arc = Arc::clone(&entry.1);
        guard.push(entry);
        return arc;
    }
    if guard.len() >= BAKED_LUT33_CACHE_CAPACITY {
        guard.remove(0);
    }
    guard.push((key, Arc::clone(&baked)));
    baked
}

/// Bakes the active 7-stage color grade pipeline into a 33x33x33 trilinear LUT
/// so CPU PNG grading evaluates one fast lookup per pixel instead of per-pixel powf().
pub fn bake_grade_lut33(s: &ColorGradeSettings, custom_lut: Option<&CubeLut3D>) -> CubeLut3D {
    bake_grade_lut33_cached_entry(s, custom_lut).lut.clone()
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
            enc.set_compression(png::Compression::Fast);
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

#[inline]
fn png_crc32_update(mut crc: u32, bytes: &[u8]) -> u32 {
    for &b in bytes {
        let idx = ((crc ^ u32::from(b)) & 0xff) as usize;
        crc = PNG_CRC32_TABLE[idx] ^ (crc >> 8);
    }
    crc
}

fn push_png_text_chunk(out: &mut Vec<u8>, key: &str, value: &str) {
    let key_bytes = key.as_bytes();
    if key_bytes.is_empty() || key_bytes.len() > 79 {
        return;
    }
    let mut val_bytes = Vec::with_capacity(value.len());
    for ch in value.chars() {
        if ch == '\0' {
            continue;
        }
        let code = ch as u32;
        if code <= 0xff {
            val_bytes.push(code as u8);
        } else {
            val_bytes.push(b'?');
        }
    }
    let data_len = key_bytes.len() + 1 + val_bytes.len();
    let Ok(len_u32) = u32::try_from(data_len) else {
        return;
    };
    out.extend_from_slice(&len_u32.to_be_bytes());
    out.extend_from_slice(b"tEXt");
    out.extend_from_slice(key_bytes);
    out.push(0);
    out.extend_from_slice(&val_bytes);

    let mut crc = 0xffff_ffff_u32;
    crc = png_crc32_update(crc, b"tEXt");
    crc = png_crc32_update(crc, key_bytes);
    crc = png_crc32_update(crc, &[0]);
    crc = png_crc32_update(crc, &val_bytes);
    out.extend_from_slice(&(!crc).to_be_bytes());
}

/// Validates PNG magic signature, `IHDR` header, and safe photo bounds without decoding pixel data.
pub fn parse_png_dimensions(png_bytes: &[u8]) -> AppResult<(u32, u32)> {
    // Minimum valid header: 8-byte signature + 4-byte len + 4-byte "IHDR" + 13-byte IHDR + 4-byte CRC = 33 bytes
    if png_bytes.len() < 33 || png_bytes[..8] != PNG_SIGNATURE {
        return Err(AppError::Message(
            "Invalid PNG signature or truncated header.".to_string(),
        ));
    }
    let ihdr_len = u32::from_be_bytes([png_bytes[8], png_bytes[9], png_bytes[10], png_bytes[11]]);
    if ihdr_len != 13 || &png_bytes[12..16] != b"IHDR" {
        return Err(AppError::Message(
            "PNG stream missing valid IHDR chunk.".to_string(),
        ));
    }
    let width = u32::from_be_bytes([png_bytes[16], png_bytes[17], png_bytes[18], png_bytes[19]]);
    let height = u32::from_be_bytes([png_bytes[20], png_bytes[21], png_bytes[22], png_bytes[23]]);
    if width == 0 || height == 0 || width > MAX_PHOTO_PNG_DIM || height > MAX_PHOTO_PNG_DIM {
        return Err(AppError::Message(format!(
            "PNG dimensions ({width}x{height}) exceed safe bounds (1..={MAX_PHOTO_PNG_DIM})."
        )));
    }
    let rgba_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| AppError::Message("PNG dimensions overflow buffer size.".to_string()))?;
    if rgba_bytes > MAX_PHOTO_PNG_BYTES {
        return Err(AppError::Message(format!(
            "PNG decoded RGBA size ({rgba_bytes} bytes) exceeds maximum allowed ({MAX_PHOTO_PNG_BYTES} bytes)."
        )));
    }
    Ok((width, height))
}

/// Attaches `Software` and optional preset `Description` `tEXt` metadata chunks to a PNG
/// by splicing directly after `IHDR` with zero pixel decode and zero deflate re-compression.
pub fn encode_png_with_metadata(
    png_bytes: &[u8],
    software: &str,
    preset_note: &str,
) -> AppResult<Vec<u8>> {
    let _ = parse_png_dimensions(png_bytes)?;

    let trimmed_note = preset_note.trim();
    let has_desc = !trimmed_note.is_empty();
    let extra = 32 + software.len() + if has_desc { 32 + trimmed_note.len() } else { 0 };
    let mut out = Vec::with_capacity(png_bytes.len().saturating_add(extra));

    // Copy PNG magic + IHDR chunk verbatim (bytes 0..33).
    out.extend_from_slice(&png_bytes[..33]);

    // Insert updated tEXt chunks immediately after IHDR.
    push_png_text_chunk(&mut out, "Software", software);
    if has_desc {
        push_png_text_chunk(&mut out, "Description", trimmed_note);
    }

    // Copy remaining chunks verbatim, skipping existing tEXt chunks with matching keys.
    let mut offset = 33usize;
    let mut saw_iend = false;
    while offset < png_bytes.len() {
        if offset + 12 > png_bytes.len() {
            return Err(AppError::Message(
                "Truncated PNG chunk header during metadata splice.".to_string(),
            ));
        }
        let chunk_len = u32::from_be_bytes([
            png_bytes[offset],
            png_bytes[offset + 1],
            png_bytes[offset + 2],
            png_bytes[offset + 3],
        ]) as usize;
        if chunk_len > 0x7fff_ffff {
            return Err(AppError::Message(
                "Invalid PNG chunk length exceeds specification limit.".to_string(),
            ));
        }
        let Some(chunk_end) = offset
            .checked_add(12)
            .and_then(|v| v.checked_add(chunk_len))
        else {
            return Err(AppError::Message(
                "PNG chunk length arithmetic overflow.".to_string(),
            ));
        };
        if chunk_end > png_bytes.len() {
            return Err(AppError::Message(
                "Truncated PNG chunk payload during metadata splice.".to_string(),
            ));
        }

        let chunk_type = &png_bytes[offset + 4..offset + 8];
        let mut skip = false;
        if chunk_type == b"tEXt" {
            let chunk_data = &png_bytes[offset + 8..offset + 8 + chunk_len];
            if let Some(nul_pos) = chunk_data.iter().position(|&b| b == 0) {
                let key = &chunk_data[..nul_pos];
                if key == b"Software" || (has_desc && key == b"Description") {
                    skip = true;
                }
            }
        }

        if !skip {
            out.extend_from_slice(&png_bytes[offset..chunk_end]);
        }

        offset = chunk_end;
        if chunk_type == b"IEND" {
            saw_iend = true;
            break;
        }
    }

    if !saw_iend {
        return Err(AppError::Message(
            "PNG stream missing IEND chunk.".to_string(),
        ));
    }

    Ok(out)
}

#[derive(Copy, Clone)]
struct Lut33AxisEntry {
    i0: u16,
    i1: u16,
    frac_q10: i32,
}

struct Lut33ByteTables {
    r: [Lut33AxisEntry; 256],
    g: [Lut33AxisEntry; 256],
    b: [Lut33AxisEntry; 256],
}

fn lut33_byte_tables() -> &'static Lut33ByteTables {
    static TABLES: OnceLock<Lut33ByteTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut r = [Lut33AxisEntry {
            i0: 0,
            i1: 0,
            frac_q10: 0,
        }; 256];
        let mut g = r;
        let mut b = r;
        for v in 0..256usize {
            let scaled = (v as f32 / 255.0) * 32.0;
            let i0 = (scaled as usize).min(32);
            let i1 = (i0 + 1).min(32);
            let frac_q10 = ((scaled - i0 as f32) * 1024.0 + 0.5) as i32;
            r[v] = Lut33AxisEntry {
                i0: i0 as u16,
                i1: i1 as u16,
                frac_q10,
            };
            g[v] = Lut33AxisEntry {
                i0: (i0 * 33) as u16,
                i1: (i1 * 33) as u16,
                frac_q10,
            };
            b[v] = Lut33AxisEntry {
                i0: (i0 * 33 * 33) as u16,
                i1: (i1 * 33 * 33) as u16,
                frac_q10,
            };
        }
        Lut33ByteTables { r, g, b }
    })
}

#[inline(always)]
fn lerp3_u16_q10(a: [u16; 3], b: [u16; 3], f: i32) -> [i32; 3] {
    let a0 = i32::from(a[0]);
    let a1 = i32::from(a[1]);
    let a2 = i32::from(a[2]);
    [
        a0 + (((i32::from(b[0]) - a0) * f) >> 10),
        a1 + (((i32::from(b[1]) - a1) * f) >> 10),
        a2 + (((i32::from(b[2]) - a2) * f) >> 10),
    ]
}

#[inline(always)]
fn lerp3_i32_q10(a: [i32; 3], b: [i32; 3], f: i32) -> [i32; 3] {
    [
        a[0] + (((b[0] - a[0]) * f) >> 10),
        a[1] + (((b[1] - a[1]) * f) >> 10),
        a[2] + (((b[2] - a[2]) * f) >> 10),
    ]
}

/// Applies an L2-resident 33x33x33 u16 fixed-point LUT (`210 KiB`) to packed RGB8 (`stride == 3`)
/// or RGBA8 (`stride == 4`) pixel bands in parallel using integer trilinear interpolation.
pub(crate) fn grade_pixels_with_lut33_packed(
    slice: &mut [u8],
    width: usize,
    stride: usize,
    packed: &[[u16; 3]],
) {
    let row_bytes = width.saturating_mul(stride);
    if row_bytes == 0 || (stride != 3 && stride != 4) {
        return;
    }
    const LUT33_LEN: usize = 33 * 33 * 33;
    if packed.len() < LUT33_LEN {
        return;
    }
    let Ok(data) = <&[[u16; 3]; LUT33_LEN]>::try_from(&packed[..LUT33_LEN]) else {
        return;
    };
    let tables = lut33_byte_tables();

    #[inline(always)]
    fn sample_lut33_u8(
        data: &[[u16; 3]; LUT33_LEN],
        tables: &Lut33ByteTables,
        r: u8,
        g: u8,
        b: u8,
    ) -> [u8; 3] {
        let re = tables.r[usize::from(r)];
        let ge = tables.g[usize::from(g)];
        let be = tables.b[usize::from(b)];

        let r0 = usize::from(re.i0);
        let r1 = usize::from(re.i1);
        let g0 = usize::from(ge.i0);
        let g1 = usize::from(ge.i1);
        let b0 = usize::from(be.i0);
        let b1 = usize::from(be.i1);

        let i00 = b0 + g0;
        let i10 = b0 + g1;
        let i01 = b1 + g0;
        let i11 = b1 + g1;

        let c00 = lerp3_u16_q10(data[i00 + r0], data[i00 + r1], re.frac_q10);
        let c10 = lerp3_u16_q10(data[i10 + r0], data[i10 + r1], re.frac_q10);
        let c01 = lerp3_u16_q10(data[i01 + r0], data[i01 + r1], re.frac_q10);
        let c11 = lerp3_u16_q10(data[i11 + r0], data[i11 + r1], re.frac_q10);

        let c0 = lerp3_i32_q10(c00, c10, ge.frac_q10);
        let c1 = lerp3_i32_q10(c01, c11, ge.frac_q10);
        let out = lerp3_i32_q10(c0, c1, be.frac_q10);
        [
            ((out[0] + 128) >> 8).clamp(0, 255) as u8,
            ((out[1] + 128) >> 8).clamp(0, 255) as u8,
            ((out[2] + 128) >> 8).clamp(0, 255) as u8,
        ]
    }

    let chunk_bytes = row_bytes.saturating_mul(16).max(row_bytes);
    if stride == 4 {
        slice.par_chunks_mut(chunk_bytes).for_each(|band| {
            for px in band.as_chunks_mut::<4>().0 {
                let out = sample_lut33_u8(data, tables, px[0], px[1], px[2]);
                px[0] = out[0];
                px[1] = out[1];
                px[2] = out[2];
            }
        });
    } else {
        slice.par_chunks_mut(chunk_bytes).for_each(|band| {
            for px in band.as_chunks_mut::<3>().0 {
                let out = sample_lut33_u8(data, tables, px[0], px[1], px[2]);
                px[0] = out[0];
                px[1] = out[1];
                px[2] = out[2];
            }
        });
    }
}

/// Applies a baked 33x33x33 unit-domain LUT to packed RGB8 (`stride == 3`) or RGBA8 (`stride == 4`)
/// pixel rows in parallel.
#[cfg(test)]
pub(crate) fn grade_pixels_with_lut33(
    slice: &mut [u8],
    width: usize,
    stride: usize,
    baked: &CubeLut3D,
) {
    if baked.size != 33 || !baked.is_unit_domain() || baked.data.len() < 33 * 33 * 33 {
        return;
    }
    let packed = pack_lut33_u16(baked);
    grade_pixels_with_lut33_packed(slice, width, stride, &packed);
}

fn decode_png_checked(png_bytes: &[u8]) -> AppResult<(Vec<u8>, png::OutputInfo)> {
    let _ = parse_png_dimensions(png_bytes)?;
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
    raw.truncate(info.buffer_size());
    Ok((raw, info))
}

fn encode_png_fast(
    pixels: &[u8],
    info: &png::OutputInfo,
    metadata: Option<(&str, &str)>,
    capacity_hint: usize,
) -> AppResult<Vec<u8>> {
    let mut out_bytes = Vec::with_capacity(capacity_hint);
    {
        let mut enc = png::Encoder::new(&mut out_bytes, info.width, info.height);
        enc.set_color(info.color_type);
        enc.set_depth(info.bit_depth);
        enc.set_compression(png::Compression::Fast);
        if let Some((software, preset_note)) = metadata {
            let _ = enc.add_text_chunk("Software".to_string(), software.to_string());
            let trimmed = preset_note.trim();
            if !trimmed.is_empty() {
                let _ = enc.add_text_chunk("Description".to_string(), trimmed.to_string());
            }
        }
        let mut writer = enc
            .write_header()
            .map_err(|e| AppError::Message(format!("PNG encode header failed: {e}")))?;
        writer
            .write_image_data(pixels)
            .map_err(|e| AppError::Message(format!("PNG encode failed: {e}")))?;
    }
    Ok(out_bytes)
}

pub fn apply_grade_to_png_bytes(
    png_bytes: &[u8],
    s: &ColorGradeSettings,
    custom_lut: Option<&CubeLut3D>,
) -> AppResult<Vec<u8>> {
    let (mut raw, info) = decode_png_checked(png_bytes)?;

    let stride = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        _ => return Ok(png_bytes.to_vec()),
    };

    if info.bit_depth != png::BitDepth::Eight {
        return Ok(png_bytes.to_vec());
    }

    let baked = bake_grade_lut33_cached_entry(s, custom_lut);
    grade_pixels_with_lut33_packed(&mut raw, info.width as usize, stride, &baked.packed_u16);
    encode_png_fast(&raw, &info, None, png_bytes.len())
}

/// Processes a captured PNG frame into the requested output format (`png`, `jpeg`, or `webp`)
/// in at most one PNG decode and one encode pass:
/// - For `png` without active grading: splices `tEXt` metadata with zero decode and zero deflate.
/// - For `png` with active grading: decodes once, grades pixels in-place, and encodes once with
///   fast compression and `tEXt` metadata attached.
/// - For `jpeg`/`webp`: decodes once, optionally grades in-place, and encodes directly.
pub fn process_captured_photo_png(
    png_bytes: &[u8],
    grade: Option<(&ColorGradeSettings, Option<&CubeLut3D>)>,
    format: &str,
    quality: u8,
    software: &str,
    preset_note: &str,
) -> AppResult<(Vec<u8>, u32, u32, &'static str)> {
    let (fmt_key, ext) = match format.trim().to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => ("jpeg", "jpg"),
        "webp" => ("webp", "webp"),
        _ => ("png", "png"),
    };

    // Fast path: PNG output with no grading needed -> zero decode, zero deflate!
    if fmt_key == "png" && grade.is_none() {
        let (width, height) = parse_png_dimensions(png_bytes)?;
        let encoded = encode_png_with_metadata(png_bytes, software, preset_note)?;
        return Ok((encoded, width, height, ext));
    }

    let (mut raw, info) = decode_png_checked(png_bytes)?;
    let (width, height) = (info.width, info.height);

    if let Some((grade_cfg, custom_lut)) = grade {
        if info.bit_depth == png::BitDepth::Eight {
            let stride = match info.color_type {
                png::ColorType::Rgb => Some(3),
                png::ColorType::Rgba => Some(4),
                _ => None,
            };
            if let Some(stride) = stride {
                let baked = bake_grade_lut33_cached_entry(grade_cfg, custom_lut);
                grade_pixels_with_lut33_packed(&mut raw, width as usize, stride, &baked.packed_u16);
            }
        }
    }

    if fmt_key == "png" {
        let encoded = encode_png_fast(
            &raw,
            &info,
            Some((software, preset_note)),
            png_bytes.len().saturating_add(128),
        )?;
        return Ok((encoded, width, height, ext));
    }

    let rgba_len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| {
            AppError::Message("Photo dimensions overflow RGBA buffer size.".to_string())
        })?;
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => raw,
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(rgba_len);
            for px in raw.as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(rgba_len);
            for px in raw.as_chunks::<2>().0 {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(rgba_len);
            for &g in &raw {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::Indexed => {
            return Err(AppError::Message(
                "Indexed PNG input is not supported for conversion.".to_string(),
            ));
        }
    };

    let q = quality.clamp(50, 100);
    let encoded = encode_image_with_format(&rgba, width, height, fmt_key, q)?;
    Ok((encoded, width, height, ext))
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

    #[test]
    #[ignore = "manual release benchmark"]
    fn bench_color_grade_pipeline() {
        use std::hint::black_box;
        use std::time::Instant;

        // Build realistic synthetic 1920x1080 RGBA image (gradients + deterministic LCG texture)
        let width: u32 = 1920;
        let height: u32 = 1080;
        let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
        let mut seed: u32 = 0x1234_5678;
        for y in 0..height as usize {
            for x in 0..width as usize {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = ((seed >> 24) & 0x0f) as u8;
                let idx = (y * width as usize + x) * 4;
                rgba[idx] = ((x * 255 / width as usize) as u8).saturating_add(noise);
                rgba[idx + 1] = ((y * 255 / height as usize) as u8).saturating_add(noise >> 1);
                rgba[idx + 2] =
                    (((x + y) * 255 / (width + height) as usize) as u8).wrapping_add(noise >> 2);
                rgba[idx + 3] = 255;
            }
        }
        let mut png_1080p = Vec::with_capacity(rgba.len() / 2);
        {
            let mut enc = png::Encoder::new(&mut png_1080p, width, height);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&rgba).unwrap();
        }
        println!(
            "Synthetic 1920x1080 PNG size: {:.2} MiB ({} bytes)",
            png_1080p.len() as f64 / (1024.0 * 1024.0),
            png_1080p.len()
        );

        let grade_preset = ColorGradeSettings {
            pro_mode_enabled: true,
            lut_preset: "teal-orange".to_string(),
            lut_intensity: 0.85,
            exposure: 0.35,
            contrast: 0.2,
            highlights: -0.25,
            shadows: 0.3,
            temperature: 0.18,
            tint: -0.05,
            saturation: 0.15,
            vibrance: 0.25,
            lift_r: 0.02,
            lift_g: 0.0,
            lift_b: -0.02,
            gamma_r: 0.04,
            gamma_g: 0.01,
            gamma_b: -0.03,
            gain_r: 0.05,
            gain_g: 0.02,
            gain_b: -0.01,
            ..ColorGradeSettings::default()
        };

        let cube33_str = bake_cube_string(&grade_preset, None, 33);
        let cube65_str = bake_cube_string(&grade_preset, None, 65);
        let lut33 = parse_cube_str(&cube33_str).unwrap();
        let lut65 = parse_cube_str(&cube65_str).unwrap();

        let grade_with_lut = ColorGradeSettings {
            lut_preset: "custom".to_string(),
            custom_lut_path: "bench_33.cube".to_string(),
            ..grade_preset.clone()
        };

        fn bench_iters<F: FnMut()>(name: &str, iters: usize, mut f: F) {
            // Warmup
            f();
            let start = Instant::now();
            for _ in 0..iters {
                f();
            }
            let elapsed = start.elapsed();
            let avg_ms = elapsed.as_secs_f64() * 1000.0 / iters as f64;
            let ops_per_sec = iters as f64 / elapsed.as_secs_f64();
            println!("{name:<46} | {avg_ms:9.3} ms | {ops_per_sec:10.1} ops/s ({iters} iters)");
        }

        println!("--- Color Grade & PNG Benchmark ---");

        // 1. encode_png_with_metadata on 1920x1080 RGBA PNG
        bench_iters("1. encode_png_with_metadata (1080p)", 5, || {
            let out = encode_png_with_metadata(
                black_box(&png_1080p),
                "Scrcpy Cam Studio 1.2",
                "LUT: teal-orange",
            )
            .unwrap();
            black_box(out);
        });

        // 2. bake_cube_string(33) with active preset + adjustments + active 33^3 LUT
        bench_iters("2a. bake_cube_string(33) [preset+adj]", 10, || {
            let s = bake_cube_string(black_box(&grade_preset), None, 33);
            black_box(s);
        });
        bench_iters("2b. bake_cube_string(33) [custom 33^3 LUT+adj]", 10, || {
            let s = bake_cube_string(black_box(&grade_with_lut), Some(black_box(&lut33)), 33);
            black_box(s);
        });

        // 3. bake_cube_string(65) with active preset + adjustments + active 33^3 LUT
        bench_iters("3a. bake_cube_string(65) [preset+adj]", 3, || {
            let s = bake_cube_string(black_box(&grade_preset), None, 65);
            black_box(s);
        });
        bench_iters("3b. bake_cube_string(65) [custom 33^3 LUT+adj]", 3, || {
            let s = bake_cube_string(black_box(&grade_with_lut), Some(black_box(&lut33)), 65);
            black_box(s);
        });

        // 4. bake_grade_lut33 (cold/uncached AND repeated/warm)
        bench_iters("4a. bake_grade_lut33 [cold/uncached]", 20, || {
            let lut =
                bake_grade_lut33_uncached(black_box(&grade_with_lut), Some(black_box(&lut33)));
            black_box(lut);
        });
        bench_iters("4b. bake_grade_lut33 [repeated/warm]", 50, || {
            let lut = bake_grade_lut33(black_box(&grade_with_lut), Some(black_box(&lut33)));
            black_box(lut);
        });

        // 5. parse_cube_str on 33^3 and 65^3
        bench_iters("5a. parse_cube_str (33^3)", 20, || {
            let lut = parse_cube_str(black_box(&cube33_str)).unwrap();
            black_box(lut);
        });
        bench_iters("5b. parse_cube_str (65^3)", 5, || {
            let lut = parse_cube_str(black_box(&cube65_str)).unwrap();
            black_box(lut);
        });

        // 6. resample_lut_rgb_base64 on 33^3 unit-domain LUT and 65^3 LUT
        bench_iters("6a. resample_lut_rgb_base64 (33^3 -> 33^3)", 50, || {
            let b64 = resample_lut_rgb_base64(black_box(&lut33), 33);
            black_box(b64);
        });
        bench_iters("6b. resample_lut_rgb_base64 (65^3 -> 33^3)", 50, || {
            let b64 = resample_lut_rgb_base64(black_box(&lut65), 33);
            black_box(b64);
        });

        // 7. apply_grade_to_png_bytes on 1920x1080 RGBA PNG (pixel-transform AND full end-to-end)
        let baked_for_px = bake_grade_lut33_cached_entry(&grade_with_lut, Some(&lut33));
        let mut px_buf = rgba.clone();
        bench_iters("7a. grade_pixels_only (1080p RGBA)", 10, || {
            grade_pixels_with_lut33_packed(
                black_box(&mut px_buf),
                width as usize,
                4,
                &baked_for_px.packed_u16,
            );
            black_box(px_buf[0]);
        });
        bench_iters("7b. apply_grade_to_png_bytes (1080p e2e)", 5, || {
            let out = apply_grade_to_png_bytes(
                black_box(&png_1080p),
                black_box(&grade_with_lut),
                Some(black_box(&lut33)),
            )
            .unwrap();
            black_box(out);
        });
    }

    #[test]
    fn encode_png_with_metadata_splices_valid_text_preserves_pixels_and_deduplicates_keys() {
        let pixels: Vec<u8> = vec![
            10, 20, 30, 255, 200, 150, 100, 128, 0, 255, 64, 255, 255, 0, 128, 64,
        ];
        let mut src_png = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut src_png, 2, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.add_text_chunk("Software".to_string(), "Old Software 0.1".to_string())
                .unwrap();
            enc.add_text_chunk("Description".to_string(), "Old Note".to_string())
                .unwrap();
            enc.add_text_chunk("Author".to_string(), "Studio User".to_string())
                .unwrap();
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&pixels).unwrap();
        }

        let spliced =
            encode_png_with_metadata(&src_png, "Scrcpy Cam Studio 1.2", "LUT: warm-film").unwrap();
        let mut reader = png::Decoder::new(Cursor::new(&spliced))
            .read_info()
            .unwrap();

        let text_chunks: Vec<(String, String)> = reader
            .info()
            .uncompressed_latin1_text
            .iter()
            .map(|c| (c.keyword.clone(), c.text.clone()))
            .collect();
        assert_eq!(
            text_chunks.iter().filter(|(k, _)| k == "Software").count(),
            1
        );
        assert_eq!(
            text_chunks
                .iter()
                .filter(|(k, _)| k == "Description")
                .count(),
            1
        );
        assert!(
            text_chunks.contains(&("Software".to_string(), "Scrcpy Cam Studio 1.2".to_string()))
        );
        assert!(text_chunks.contains(&("Description".to_string(), "LUT: warm-film".to_string())));
        assert!(text_chunks.contains(&("Author".to_string(), "Studio User".to_string())));

        let mut decoded = vec![0u8; reader.output_buffer_size()];
        let info = reader.next_frame(&mut decoded).unwrap();
        assert_eq!((info.width, info.height), (2, 2));
        assert_eq!(&decoded[..info.buffer_size()], pixels.as_slice());

        // Non-Latin-1 characters and NULs must be sanitized cleanly into valid Latin-1 tEXt.
        let sanitized = encode_png_with_metadata(&src_png, "Studio\0App", "Look ✨ café").unwrap();
        let reader2 = png::Decoder::new(Cursor::new(&sanitized))
            .read_info()
            .unwrap();
        let texts2: Vec<(String, String)> = reader2
            .info()
            .uncompressed_latin1_text
            .iter()
            .map(|c| (c.keyword.clone(), c.text.clone()))
            .collect();
        assert!(texts2.contains(&("Software".to_string(), "StudioApp".to_string())));
        assert!(texts2.contains(&("Description".to_string(), "Look ? café".to_string())));

        // Invalid/truncated PNG must be rejected.
        assert!(encode_png_with_metadata(b"not a png", "Studio", "").is_err());
        assert!(encode_png_with_metadata(&src_png[..20], "Studio", "").is_err());
        assert!(encode_png_with_metadata(&src_png[..src_png.len() - 4], "Studio", "").is_err());
    }

    #[test]
    fn fixed_point_cube_formatting_matches_std_format_across_edge_cases() {
        let edge_cases: [f32; 16] = [
            -0.5,
            -0.0,
            0.0,
            1e-7,
            4.999_999e-7,
            5.000_001e-7,
            0.000_001,
            0.123_456_5,
            0.123_457_5,
            0.5,
            0.999_999_4,
            0.999_999_5,
            0.999_999_9,
            1.0,
            1.000_001,
            2.5,
        ];
        for &v in &edge_cases {
            let mut buf = [0u8; 8];
            write_unit_fixed6(&mut buf, v);
            let got = std::str::from_utf8(&buf).unwrap();
            let clamped = if v <= 0.0 { 0.0_f32 } else { v.min(1.0) };
            let expected = format!("{clamped:.6}");
            assert_eq!(got, expected, "mismatch for v={v:?}");
        }

        // Sweep 10,001 values across [0.0, 1.0].
        for i in 0..=10_000u32 {
            let v = i as f32 / 10_000.0;
            let mut buf = [0u8; 8];
            write_unit_fixed6(&mut buf, v);
            let got = std::str::from_utf8(&buf).unwrap();
            let expected = format!("{v:.6}");
            assert_eq!(got, expected, "sweep mismatch at i={i} v={v:?}");
        }
    }

    #[test]
    fn bake_grade_lut33_cache_matches_uncached_and_invalidates_on_changes() {
        let mut g1 = ColorGradeSettings {
            pro_mode_enabled: true,
            lut_preset: "teal-orange".to_string(),
            exposure: 0.2,
            gain_b: 0.1,
            ..ColorGradeSettings::default()
        };
        let uncached = bake_grade_lut33_uncached(&g1, None);
        let cached1 = bake_grade_lut33(&g1, None);
        let cached2 = bake_grade_lut33(&g1, None);
        assert_eq!(uncached.data, cached1.data);
        assert_eq!(cached1.data, cached2.data);

        // Changing gain_b must produce a distinct LUT.
        g1.gain_b = -0.2;
        let cached_changed = bake_grade_lut33(&g1, None);
        assert_ne!(cached1.data, cached_changed.data);
    }

    #[test]
    fn parse_cube_fast_path_handles_crlf_comments_mixed_case_domains_and_exponents() {
        let raw = "\
# Leading comment\r\n\
  title \"Mixed Case LUT\"  \r\n\
lut_3d_size 2\r\n\
domain_min -0.5 0.0 0.0\r\n\
DOMAIN_MAX 1.5 1.0 1.0\r\n\
\r\n\
# Data entries with CRLF, tabs, and scientific notation\r\n\
0.0\t0.0\t0.0\r\n\
1.0e0 0.0 0.0\r\n\
0.0 1.0 0.0\r\n\
1.0 1.0 0.0\r\n\
0.0 0.0 1.0\r\n\
1.0 0.0 1.0\r\n\
0.0 1.0 1.0\r\n\
1.000000 1.000000 1.000000\r\n";

        let lut = parse_cube_str(raw).unwrap();
        assert_eq!(lut.title, "Mixed Case LUT");
        assert_eq!(lut.size, 2);
        assert_eq!(lut.domain_min, [-0.5, 0.0, 0.0]);
        assert_eq!(lut.domain_max, [1.5, 1.0, 1.0]);
        assert_eq!(lut.data.len(), 8);
        assert!(approx_eq(lut.data[1][0], 1.0, 1e-6));

        // Verify fast float parser matches std::str::parse::<f32>() on decimals.
        for i in -2000..=2000i32 {
            let s = format!("{:.6}", i as f64 * 0.000_513);
            let fast = parse_cube_f32(&s).unwrap();
            let std_v = s.parse::<f32>().unwrap();
            assert_eq!(fast, std_v, "float parse mismatch for {s}");
        }
    }

    #[test]
    fn resample_lut_fast_path_matches_trilinear_sampling_byte_for_byte() {
        let grade = ColorGradeSettings {
            pro_mode_enabled: true,
            lut_preset: "teal-orange".to_string(),
            exposure: 0.25,
            contrast: 0.15,
            saturation: 0.2,
            ..ColorGradeSettings::default()
        };
        let lut33 = bake_grade_lut33_uncached(&grade, None);
        let fast_bytes = STANDARD
            .decode(resample_lut_rgb_base64(&lut33, 33))
            .unwrap();

        let mut ref_bytes = Vec::with_capacity(33 * 33 * 33 * 3);
        let denom = 32.0_f32;
        for b_i in 0..33 {
            let bf = b_i as f32 / denom;
            for g_i in 0..33 {
                let gf = g_i as f32 / denom;
                for r_i in 0..33 {
                    let rf = r_i as f32 / denom;
                    let [ro, go, bo] = lut33.sample([rf, gf, bf]);
                    ref_bytes.push((ro.clamp(0.0, 1.0) * 255.0).round() as u8);
                    ref_bytes.push((go.clamp(0.0, 1.0) * 255.0).round() as u8);
                    ref_bytes.push((bo.clamp(0.0, 1.0) * 255.0).round() as u8);
                }
            }
        }
        assert_eq!(fast_bytes, ref_bytes);

        // Also check cross-size resampling (17^3 -> 33^3) against direct CubeLut3D::sample.
        let lut17 = parse_cube_str(&bake_cube_string(&grade, None, 17)).unwrap();
        let fast_cross = STANDARD
            .decode(resample_lut_rgb_base64(&lut17, 33))
            .unwrap();
        let mut ref_cross = Vec::with_capacity(33 * 33 * 33 * 3);
        for b_i in 0..33 {
            let bf = b_i as f32 / denom;
            for g_i in 0..33 {
                let gf = g_i as f32 / denom;
                for r_i in 0..33 {
                    let rf = r_i as f32 / denom;
                    let [ro, go, bo] = lut17.sample([rf, gf, bf]);
                    ref_cross.push((ro.clamp(0.0, 1.0) * 255.0).round() as u8);
                    ref_cross.push((go.clamp(0.0, 1.0) * 255.0).round() as u8);
                    ref_cross.push((bo.clamp(0.0, 1.0) * 255.0).round() as u8);
                }
            }
        }
        assert_eq!(fast_cross, ref_cross);
    }

    #[test]
    fn grade_pixels_with_lut33_matches_direct_sample_and_process_captured_photo_works() {
        let grade = ColorGradeSettings {
            pro_mode_enabled: true,
            lut_preset: "warm-film".to_string(),
            exposure: 0.2,
            saturation: 0.15,
            ..ColorGradeSettings::default()
        };
        let baked = bake_grade_lut33(&grade, None);
        let mut rgba = Vec::with_capacity(256 * 4);
        for i in 0..256u16 {
            rgba.push(i as u8);
            rgba.push((255 - i) as u8);
            rgba.push(((i * 3) & 0xff) as u8);
            rgba.push((i & 0x7f) as u8);
        }
        let mut expected = rgba.clone();
        for px in expected.as_chunks_mut::<4>().0 {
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
        grade_pixels_with_lut33(&mut rgba, 256, 4, &baked);
        for (i, (got, exp)) in rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(expected.as_chunks::<4>().0.iter())
            .enumerate()
        {
            assert_eq!(got[3], exp[3], "alpha mismatch at px {i}");
            for ch in 0..3 {
                let diff = got[ch].abs_diff(exp[ch]);
                assert!(
                    diff <= 1,
                    "px {i} ch {ch}: got={} expected={} diff={diff}",
                    got[ch],
                    exp[ch]
                );
            }
        }

        // Verify process_captured_photo_png across ungraded PNG, graded PNG, JPEG, WebP.
        let src_png = encode_image_with_format(&expected, 16, 16, "png", 92).unwrap();
        let (ungraded_png, w, h, ext) = process_captured_photo_png(
            &src_png,
            None,
            "png",
            92,
            "Scrcpy Cam Studio 1.2",
            "LUT: none",
        )
        .unwrap();
        assert_eq!((w, h, ext), (16, 16, "png"));
        let dec = png::Decoder::new(Cursor::new(&ungraded_png))
            .read_info()
            .unwrap();
        assert!(dec
            .info()
            .uncompressed_latin1_text
            .iter()
            .any(|t| t.keyword == "Software" && t.text == "Scrcpy Cam Studio 1.2"));

        let (graded_png, w2, h2, ext2) = process_captured_photo_png(
            &src_png,
            Some((&grade, None)),
            "png",
            92,
            "Scrcpy Cam Studio 1.2",
            "LUT: warm-film",
        )
        .unwrap();
        assert_eq!((w2, h2, ext2), (16, 16, "png"));
        let dec2 = png::Decoder::new(Cursor::new(&graded_png))
            .read_info()
            .unwrap();
        assert!(dec2
            .info()
            .uncompressed_latin1_text
            .iter()
            .any(|t| t.keyword == "Description" && t.text == "LUT: warm-film"));

        let (graded_jpg, _, _, ext_jpg) = process_captured_photo_png(
            &src_png,
            Some((&grade, None)),
            "jpeg",
            90,
            "Scrcpy Cam Studio 1.2",
            "",
        )
        .unwrap();
        assert_eq!(ext_jpg, "jpg");
        assert!(graded_jpg.starts_with(&[0xFF, 0xD8, 0xFF]));

        let (graded_webp, _, _, ext_webp) = process_captured_photo_png(
            &src_png,
            Some((&grade, None)),
            "webp",
            90,
            "Scrcpy Cam Studio 1.2",
            "",
        )
        .unwrap();
        assert_eq!(ext_webp, "webp");
        assert!(graded_webp.starts_with(b"RIFF") && &graded_webp[8..12] == b"WEBP");
    }

    #[test]
    fn grade_pow_luts_and_golden_vectors_stay_within_strict_1e5_tolerance() {
        let luts = grade_pow_luts();
        for i in 0..=10_000u32 {
            let x = i as f32 / 10_000.0;
            let e22 = (sample_pow_lut(&luts.pow22, x) - x.powf(2.2)).abs();
            let e16 = (sample_pow_lut(&luts.pow16_sqrt, x.sqrt()) - x.powf(1.6)).abs();
            let e14 = (sample_pow_lut(&luts.pow14_sqrt, x.sqrt()) - x.powf(1.4)).abs();
            let e118 = (sample_pow_lut(&luts.pow118_sqrt, x.sqrt()) - x.powf(1.18)).abs();
            assert!(e22 < 1e-6, "pow22 err {e22} at x={x}");
            assert!(e16 < 2e-6, "pow16 err {e16} at x={x}");
            assert!(e14 < 2e-6, "pow14 err {e14} at x={x}");
            assert!(e118 < 2e-6, "pow118 err {e118} at x={x}");
        }

        #[derive(serde::Deserialize)]
        struct GoldenCase {
            name: String,
            settings: ColorGradeSettings,
            samples: Vec<([f32; 3], [f32; 3])>,
        }
        let raw = include_str!("../tests/grade_golden.json");
        let cases: Vec<GoldenCase> = serde_json::from_str(raw).unwrap();
        let mut max_delta = 0.0_f32;
        for case in cases {
            let prep = PreparedGrade::new(&case.settings, None);
            for (input, expected) in case.samples {
                let got = prep.evaluate(input);
                for ch in 0..3 {
                    let delta = (got[ch] - expected[ch]).abs();
                    if delta > max_delta {
                        max_delta = delta;
                    }
                    assert!(
                        delta < 1e-5,
                        "strict golden mismatch {} input {:?} ch {ch}: got={} exp={} delta={delta}",
                        case.name,
                        input,
                        got[ch],
                        expected[ch]
                    );
                }
            }
        }
        assert!(max_delta < 1e-5, "max_delta={max_delta}");
    }
}
