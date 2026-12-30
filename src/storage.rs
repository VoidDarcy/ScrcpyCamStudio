use crate::error::AppResult;
use crate::models::{AppConfig, PhotoFileItem, PresetItem, RecordingFileItem};
use chrono::{DateTime, Local};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub fn app_root_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            return parent.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn app_data_root() -> PathBuf {
    dirs::data_local_dir()
        .map(|d| d.join("ScrcpyCamStudio"))
        .unwrap_or_else(app_root_dir)
}

pub fn data_dir() -> PathBuf {
    let dir = app_data_root().join("data");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn default_recordings_dir() -> PathBuf {
    let dir = dirs::video_dir()
        .map(|d| d.join("ScrcpyCamStudio"))
        .unwrap_or_else(|| app_data_root().join("recordings"));
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn default_photos_dir() -> PathBuf {
    let dir = dirs::picture_dir()
        .map(|d| d.join("ScrcpyCamStudio"))
        .unwrap_or_else(|| app_data_root().join("photos"));
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn default_tools_dir() -> PathBuf {
    let dir = app_data_root().join("tools").join("scrcpy");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn luts_dir() -> PathBuf {
    let dir = app_data_root().join("luts");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn preview_dir() -> PathBuf {
    let dir = app_data_root().join("preview");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn updates_dir() -> PathBuf {
    let dir = app_data_root().join("updates");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn custom_preview_svg_file() -> PathBuf {
    preview_dir().join("custom_preview.svg")
}

pub fn custom_app_icon_png_file() -> PathBuf {
    preview_dir().join("custom_app_icon.png")
}

pub fn custom_app_icon_ico_file() -> PathBuf {
    preview_dir().join("custom_app_icon.ico")
}

/// Maximum allowed icon PNG dimensions (width or height) and decoded RGBA buffer size (4 MiB).
pub const MAX_ICON_PNG_DIM: u32 = 1024;
pub const MAX_ICON_PNG_BYTES: usize = 4 * 1024 * 1024;

/// Maximum allowed full-resolution photo PNG dimensions and decoded buffer size (256 MiB).
pub const MAX_PHOTO_PNG_DIM: u32 = 16_384;
pub const MAX_PHOTO_PNG_BYTES: usize = 256 * 1024 * 1024;

/// Validates PNG header dimensions and decoded output buffer size BEFORE allocating memory.
pub fn validate_png_bounds(
    width: u32,
    height: u32,
    output_buffer_size: usize,
    max_dim: u32,
    max_bytes: usize,
    label: &str,
) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err(format!(
            "Invalid {label} PNG dimensions ({width}x{height})."
        ));
    }
    if width > max_dim || height > max_dim {
        return Err(format!(
            "{label} PNG dimensions ({width}x{height}) exceed maximum allowed ({max_dim}x{max_dim})."
        ));
    }
    if output_buffer_size == 0 || output_buffer_size > max_bytes {
        return Err(format!(
            "{label} PNG decoded buffer ({output_buffer_size} bytes) exceeds maximum allowed ({max_bytes} bytes)."
        ));
    }
    Ok(())
}

/// Decodes an 8-bit PNG byte slice into packed RGBA8 pixels `(rgba, width, height)`.
pub fn decode_png_rgba(png_bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let mut decoder = png::Decoder::new_with_limits(
        std::io::Cursor::new(png_bytes),
        png::Limits {
            bytes: MAX_ICON_PNG_BYTES,
        },
    );
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("Invalid PNG icon header: {e}"))?;
    let hdr = reader.info();
    let out_size = reader.output_buffer_size();
    validate_png_bounds(
        hdr.width,
        hdr.height,
        out_size,
        MAX_ICON_PNG_DIM,
        MAX_ICON_PNG_BYTES,
        "icon",
    )?;
    let rgba_len = (hdr.width as usize)
        .checked_mul(hdr.height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "Icon PNG dimensions overflow buffer size.".to_string())?;
    if rgba_len > MAX_ICON_PNG_BYTES {
        return Err(format!(
            "icon PNG RGBA size ({rgba_len} bytes) exceeds maximum allowed ({MAX_ICON_PNG_BYTES} bytes)."
        ));
    }
    let mut buf = vec![0u8; out_size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("Could not decode PNG icon frame: {e}"))?;
    let bytes = &buf[..info.buffer_size()];
    let w = info.width;
    let h = info.height;
    let rgba = match info.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(rgba_len);
            for chunk in bytes.as_chunks::<3>().0 {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(rgba_len);
            for chunk in bytes.as_chunks::<2>().0 {
                out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(rgba_len);
            for &g in bytes {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        other => {
            return Err(format!("Unsupported PNG color type for icon: {other:?}"));
        }
    };
    Ok((rgba, w, h))
}

/// Writes a single-image Windows `.ico` wrapping a PNG payload (standard Vista+ PNG-in-ICO format).
pub fn write_single_png_ico(
    png_bytes: &[u8],
    width: u32,
    height: u32,
    out_path: &Path,
) -> Result<(), String> {
    if png_bytes.is_empty() {
        return Err("PNG payload is empty.".to_string());
    }
    let payload_len = u32::try_from(png_bytes.len())
        .map_err(|_| "Icon PNG is too large for .ico.".to_string())?;
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Could not create icon directory: {e}"))?;
    }
    let w_byte = if width >= 256 {
        0u8
    } else {
        u8::try_from(width).unwrap_or(0)
    };
    let h_byte = if height >= 256 {
        0u8
    } else {
        u8::try_from(height).unwrap_or(0)
    };

    let mut ico = Vec::with_capacity(22 + png_bytes.len());
    // ICONDIR (6 bytes)
    ico.extend_from_slice(&0u16.to_le_bytes()); // reserved
    ico.extend_from_slice(&1u16.to_le_bytes()); // type = 1 (icon)
    ico.extend_from_slice(&1u16.to_le_bytes()); // count = 1
                                                // ICONDIRENTRY (16 bytes)
    ico.push(w_byte);
    ico.push(h_byte);
    ico.push(0); // color count
    ico.push(0); // reserved
    ico.extend_from_slice(&1u16.to_le_bytes()); // color planes
    ico.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
    ico.extend_from_slice(&payload_len.to_le_bytes()); // size in bytes
    ico.extend_from_slice(&22u32.to_le_bytes()); // offset (6 + 16)
    ico.extend_from_slice(png_bytes);

    fs::write(out_path, ico).map_err(|e| format!("Could not write .ico file: {e}"))
}

pub fn config_file_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn presets_file_path() -> PathBuf {
    data_dir().join("presets.json")
}

pub fn load_config() -> AppConfig {
    load_config_from(&config_file_path(), &default_recordings_dir())
}

pub enum OpenTarget {
    Path(PathBuf),
    Url(String),
}

const ALLOWED_GITHUB_URL_PREFIX: &str = "https://github.com/VoidDarcy/ScrcpyCamStudio/";

pub fn validate_open_path(raw: &str, allowed_dirs: &[PathBuf]) -> Result<OpenTarget, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err("Refused empty or invalid path.".to_string());
    }
    if trimmed.contains("://") || trimmed.to_ascii_lowercase().starts_with("ms-") {
        if trimmed.starts_with(ALLOWED_GITHUB_URL_PREFIX)
            && !trimmed.contains("..")
            && !trimmed.contains('@')
            && !trimmed.chars().any(char::is_whitespace)
        {
            return Ok(OpenTarget::Url(trimmed.to_string()));
        }
        return Err("Refused to open untrusted URL scheme or host.".to_string());
    }

    let canon_target =
        fs::canonicalize(trimmed).map_err(|_| "Target path does not exist.".to_string())?;
    for dir in allowed_dirs {
        if let Ok(canon_dir) = fs::canonicalize(dir) {
            if canon_target.starts_with(&canon_dir) {
                return Ok(OpenTarget::Path(canon_target));
            }
        }
    }
    Err("Refused to open path outside Studio-managed folders.".to_string())
}

pub fn load_config_from(path: &Path, fallback_record_dir: &Path) -> AppConfig {
    if let Ok(raw) = fs::read_to_string(path) {
        match serde_json::from_str::<AppConfig>(&raw) {
            Ok(mut cfg) => {
                if cfg.record_dir.trim().is_empty() {
                    cfg.record_dir = fallback_record_dir.to_string_lossy().into_owned();
                }
                if cfg.theme_name.trim().is_empty() {
                    cfg.theme_name = "oled".to_string();
                }
                return cfg;
            }
            Err(_) if !raw.trim().is_empty() => {
                let ts = Local::now().format("%Y%m%d_%H%M%S");
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("config.json");
                let bak_path = path.with_file_name(format!("{name}.bak.{ts}"));
                let _ = fs::copy(path, &bak_path);
            }
            Err(_) => {}
        }
    }

    AppConfig {
        record_dir: fallback_record_dir.to_string_lossy().into_owned(),
        theme_name: "oled".to_string(),
        ..AppConfig::default()
    }
}

pub fn save_config(config: &AppConfig) -> AppResult<()> {
    save_config_to(config, &config_file_path())
}

pub(crate) fn write_file_atomic(path: &Path, contents: impl AsRef<[u8]>) -> AppResult<()> {
    static ATOMIC_TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_name = format!(
        "{}.{}.{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("state.json"),
        std::process::id(),
        seq
    );
    let tmp_path = path.with_file_name(tmp_name);
    {
        use std::io::Write as _;
        let mut f = fs::File::create(&tmp_path)?;
        if let Err(e) = f.write_all(contents.as_ref()).and_then(|()| f.sync_all()) {
            let _ = fs::remove_file(&tmp_path);
            return Err(e.into());
        }
    }
    if fs::rename(&tmp_path, path).is_err() {
        let _ = fs::remove_file(path);
        if let Err(e) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(e.into());
        }
    }
    Ok(())
}

pub fn save_config_to(config: &AppConfig, path: &Path) -> AppResult<()> {
    let json = serde_json::to_string_pretty(config)?;
    write_file_atomic(path, &json)
}

pub fn load_custom_presets() -> Vec<PresetItem> {
    load_custom_presets_from(&presets_file_path())
}

pub fn load_custom_presets_from(path: &Path) -> Vec<PresetItem> {
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(list) = serde_json::from_str::<Vec<PresetItem>>(&raw) {
            return list;
        }
    }
    Vec::new()
}

pub fn save_custom_presets(presets: &[PresetItem]) -> AppResult<()> {
    save_custom_presets_to(presets, &presets_file_path())
}

pub fn save_custom_presets_to(presets: &[PresetItem], path: &Path) -> AppResult<()> {
    let json = serde_json::to_string_pretty(presets)?;
    write_file_atomic(path, &json)
}

const PHOTO_DIM_CACHE_MAX_ENTRIES: usize = 4096;
type PhotoDimCacheEntry = (u64, u64, Option<(u32, u32)>, DateTime<Local>);
type PhotoDimCacheMap = HashMap<PathBuf, PhotoDimCacheEntry>;

fn photo_dim_cache() -> &'static Mutex<PhotoDimCacheMap> {
    static CACHE: OnceLock<Mutex<PhotoDimCacheMap>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[inline]
fn system_time_to_nanos_u64(t: std::time::SystemTime) -> u64 {
    t.duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[inline]
fn pathbuf_into_string_lossy(path: PathBuf) -> String {
    path.into_os_string()
        .into_string()
        .unwrap_or_else(|os| os.to_string_lossy().into_owned())
}

#[inline]
fn recording_ext_from_name(name: &str) -> Option<&'static str> {
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    if ext.eq_ignore_ascii_case("mp4") {
        Some("mp4")
    } else if ext.eq_ignore_ascii_case("mkv") {
        Some("mkv")
    } else if ext.eq_ignore_ascii_case("mov") {
        Some("mov")
    } else if ext.eq_ignore_ascii_case("webm") {
        Some("webm")
    } else {
        None
    }
}

#[inline]
fn photo_ext_from_name(name: &str) -> Option<&'static str> {
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    if ext.eq_ignore_ascii_case("png") {
        Some("png")
    } else if ext.eq_ignore_ascii_case("jpg") {
        Some("jpg")
    } else if ext.eq_ignore_ascii_case("jpeg") {
        Some("jpeg")
    } else if ext.eq_ignore_ascii_case("webp") {
        Some("webp")
    } else {
        None
    }
}

fn read_dir_or_create(dir: &Path) -> Option<fs::ReadDir> {
    match fs::read_dir(dir) {
        Ok(rd) => Some(rd),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let _ = fs::create_dir_all(dir);
            fs::read_dir(dir).ok()
        }
        Err(_) => None,
    }
}

fn entry_file_metadata(entry: &fs::DirEntry) -> Option<fs::Metadata> {
    let meta = entry.metadata().ok()?;
    if meta.file_type().is_symlink() {
        let target = fs::metadata(entry.path()).ok()?;
        target.is_file().then_some(target)
    } else {
        meta.is_file().then_some(meta)
    }
}

pub fn list_recordings(record_dir: &str) -> Vec<RecordingFileItem> {
    let dir = if record_dir.trim().is_empty() {
        default_recordings_dir()
    } else {
        PathBuf::from(record_dir.trim())
    };

    let mut items = Vec::new();
    let Some(entries) = read_dir_or_create(&dir) else {
        return items;
    };

    for entry in entries.flatten() {
        let file_name_os = entry.file_name();
        let Some(name_str) = file_name_os.to_str() else {
            continue;
        };
        let Some(ext) = recording_ext_from_name(name_str) else {
            continue;
        };
        let Some(meta) = entry_file_metadata(&entry) else {
            continue;
        };
        let modified: DateTime<Local> = meta
            .modified()
            .map(DateTime::<Local>::from)
            .unwrap_or_else(|_| Local::now());
        let name = file_name_os
            .into_string()
            .unwrap_or_else(|os| os.to_string_lossy().into_owned());
        items.push(RecordingFileItem {
            name,
            full_path: pathbuf_into_string_lossy(entry.path()),
            extension: ext.to_string(),
            size_bytes: meta.len(),
            modified_at: modified,
        });
    }

    items.sort_unstable_by_key(|a| std::cmp::Reverse(a.modified_at));
    items
}

fn read_png_dimensions(path: &Path) -> Option<(u32, u32)> {
    let mut file = fs::File::open(path).ok()?;
    let mut header = [0u8; 24];
    use std::io::Read as _;
    if file.read_exact(&mut header).is_err() {
        return None;
    }
    if &header[..8] != b"\x89PNG\r\n\x1a\n" || &header[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([header[16], header[17], header[18], header[19]]);
    let h = u32::from_be_bytes([header[20], header[21], header[22], header[23]]);
    Some((w, h))
}

pub fn list_photos(photo_dir: &Path) -> Vec<PhotoFileItem> {
    let Some(entries) = read_dir_or_create(photo_dir) else {
        return Vec::new();
    };

    struct PendingPhoto {
        path: PathBuf,
        name: String,
        ext: &'static str,
        size_bytes: u64,
        mtime: Option<std::time::SystemTime>,
        modified_nanos: u64,
        modified_at: Option<DateTime<Local>>,
        dims: Option<Option<(u32, u32)>>,
    }

    let mut pending = Vec::new();
    for entry in entries.flatten() {
        let file_name_os = entry.file_name();
        let Some(name_str) = file_name_os.to_str() else {
            continue;
        };
        let Some(ext) = photo_ext_from_name(name_str) else {
            continue;
        };
        let Some(meta) = entry_file_metadata(&entry) else {
            continue;
        };
        let mtime = meta.modified().ok();
        let modified_nanos = mtime.map_or(0, system_time_to_nanos_u64);
        let name = file_name_os
            .into_string()
            .unwrap_or_else(|os| os.to_string_lossy().into_owned());
        pending.push(PendingPhoto {
            path: entry.path(),
            name,
            ext,
            size_bytes: meta.len(),
            mtime,
            modified_nanos,
            modified_at: None,
            dims: None,
        });
    }

    if pending.is_empty() {
        return Vec::new();
    }

    // Batch-resolve cached dimensions and localized timestamps under a single lock acquisition
    let mut miss_indices = Vec::new();
    if let Ok(cache) = photo_dim_cache().lock() {
        for (idx, p) in pending.iter_mut().enumerate() {
            if let Some(&(cached_mtime, cached_len, cached_dims, cached_dt)) = cache.get(&p.path) {
                if cached_mtime == p.modified_nanos && cached_len == p.size_bytes {
                    p.dims = Some(cached_dims);
                    p.modified_at = Some(cached_dt);
                    continue;
                }
            }
            miss_indices.push(idx);
        }
    } else {
        miss_indices.extend(0..pending.len());
    }

    // Read headers only for cache misses, outside the cache lock
    if !miss_indices.is_empty() {
        let mut resolved = Vec::with_capacity(miss_indices.len());
        for &idx in &miss_indices {
            let p = &mut pending[idx];
            let dims = if p.ext == "png" {
                read_png_dimensions(&p.path)
            } else {
                image::image_dimensions(&p.path).ok()
            };
            let dt = p
                .mtime
                .map(DateTime::<Local>::from)
                .unwrap_or_else(Local::now);
            p.dims = Some(dims);
            p.modified_at = Some(dt);
            resolved.push((p.path.clone(), p.modified_nanos, p.size_bytes, dims, dt));
        }

        if let Ok(mut cache) = photo_dim_cache().lock() {
            if cache.len() + resolved.len() > PHOTO_DIM_CACHE_MAX_ENTRIES {
                cache.clear();
            }
            for (path, mtime, len, dims, dt) in resolved {
                cache.insert(path, (mtime, len, dims, dt));
            }
        }
    }

    let mut items: Vec<PhotoFileItem> = pending
        .into_iter()
        .map(|p| {
            let (width, height) = p.dims.flatten().unwrap_or((0, 0));
            let modified_at = p.modified_at.unwrap_or_else(Local::now);
            PhotoFileItem {
                name: p.name,
                full_path: pathbuf_into_string_lossy(p.path),
                extension: p.ext.to_string(),
                width,
                height,
                size_bytes: p.size_bytes,
                modified_at,
            }
        })
        .collect();

    items.sort_unstable_by_key(|a| std::cmp::Reverse(a.modified_at));
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::StudioSettings;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("scrcpy_studio_test_{label}_{nanos}"))
    }

    #[test]
    fn config_round_trip() {
        let dir = unique_temp_dir("cfg");
        let cfg_path = dir.join("config.json");
        let rec_dir = dir.join("recordings");
        let cfg = AppConfig {
            has_completed_setup: true,
            last_settings: Some(StudioSettings::default()),
            record_dir: rec_dir.to_string_lossy().into_owned(),
            ..AppConfig::default()
        };

        save_config_to(&cfg, &cfg_path).unwrap();
        let loaded = load_config_from(&cfg_path, &rec_dir);
        assert!(loaded.has_completed_setup);
        let settings = loaded.last_settings.unwrap();
        assert_eq!(settings.window_title, "ScrcpyCam-OBS");
        assert_eq!(settings.camera_ar, "16:10");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn app_storage_paths_live_in_dedicated_app_folder() {
        let data = app_data_root();
        assert!(data.ends_with("ScrcpyCamStudio"));
        assert!(default_tools_dir()
            .ends_with(Path::new("ScrcpyCamStudio").join("tools").join("scrcpy")));
        let rec = default_recordings_dir();
        assert!(
            rec.ends_with("ScrcpyCamStudio")
                || rec.ends_with(Path::new("ScrcpyCamStudio").join("recordings"))
        );
        let photos = default_photos_dir();
        assert!(
            photos.ends_with("ScrcpyCamStudio")
                || photos.ends_with(Path::new("ScrcpyCamStudio").join("photos"))
        );
    }

    #[test]
    fn list_photos_filters_and_reads_png_dimensions() {
        let dir = unique_temp_dir("photos");
        fs::create_dir_all(&dir).unwrap();
        let png_path = dir.join("Photo_test.png");
        let file = fs::File::create(&png_path).unwrap();
        let mut enc = png::Encoder::new(file, 4, 2);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(&[255u8; 4 * 2 * 4]).unwrap();

        fs::write(dir.join("ignore.txt"), b"skip").unwrap();
        let items = list_photos(&dir);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].width, 4);
        assert_eq!(items[0].height, 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn decode_png_rgba_and_write_ico_round_trip() {
        let dir = unique_temp_dir("ico");
        fs::create_dir_all(&dir).unwrap();
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 4, 4);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&[128u8; 4 * 4 * 4]).unwrap();
        }
        let (rgba, w, h) = decode_png_rgba(&png_bytes).unwrap();
        assert_eq!((w, h), (4, 4));
        assert_eq!(rgba.len(), 64);

        let ico_path = dir.join("test.ico");
        write_single_png_ico(&png_bytes, w, h, &ico_path).unwrap();
        let ico = fs::read(&ico_path).unwrap();
        assert_eq!(ico.len(), 22 + png_bytes.len());
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 1, 0]);
        assert_eq!(&ico[22..30], b"\x89PNG\r\n\x1a\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_config_json_deserializes_with_defaults() {
        let dir = unique_temp_dir("legacy");
        fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("config.json");
        let rec_dir = dir.join("recordings");
        fs::write(
            &cfg_path,
            r#"{"has_completed_setup": true, "last_settings": {"camera_ar": "16:9", "window_title": "LegacyCam"}}"#,
        )
        .unwrap();
        let loaded = load_config_from(&cfg_path, &rec_dir);
        assert!(loaded.has_completed_setup);
        assert_eq!(loaded.record_dir, rec_dir.to_string_lossy().into_owned());
        assert_eq!(loaded.theme_name, "oled");
        let s = loaded.last_settings.unwrap();
        assert_eq!(s.camera_ar, "16:9");
        assert_eq!(s.window_title, "LegacyCam");
        assert!(!s.color_grade.pro_mode_enabled);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_config_is_backed_up_before_falling_back_to_defaults() {
        let dir = unique_temp_dir("corrupt_bak");
        fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("config.json");
        let rec_dir = dir.join("recordings");
        fs::write(&cfg_path, "{broken json!!!").unwrap();
        let loaded = load_config_from(&cfg_path, &rec_dir);
        assert_eq!(loaded.theme_name, "oled");
        let has_bak = fs::read_dir(&dir).unwrap().flatten().any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("config.json.bak.")
        });
        assert!(has_bak, "expected config.json.bak.* backup file");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validate_open_path_allows_managed_dirs_and_repo_urls_only() {
        let dir = unique_temp_dir("open_allow");
        let inside = dir.join("allowed");
        let outside = dir.join("outside");
        fs::create_dir_all(&inside).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let ok_file = inside.join("clip.mp4");
        let bad_file = outside.join("secret.txt");
        fs::write(&ok_file, b"ok").unwrap();
        fs::write(&bad_file, b"nope").unwrap();

        let allowed = vec![inside];
        assert!(matches!(
            validate_open_path(&ok_file.to_string_lossy(), &allowed),
            Ok(OpenTarget::Path(_))
        ));
        assert!(validate_open_path(&bad_file.to_string_lossy(), &allowed).is_err());
        assert!(matches!(
            validate_open_path(
                "https://github.com/VoidDarcy/ScrcpyCamStudio/releases/tag/v1.2.0",
                &allowed
            ),
            Ok(OpenTarget::Url(_))
        ));
        assert!(validate_open_path("https://evil.example/payload.exe", &allowed).is_err());
        assert!(validate_open_path("ms-msdt:/id PCWDiagnostic", &allowed).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    fn make_png_ihdr_only(width: u32, height: u32) -> Vec<u8> {
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc: u32 = 0xffff_ffff;
            for &b in bytes {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xedb8_8320 & mask);
                }
            }
            !crc
        }

        let mut png_bytes = Vec::with_capacity(64);
        png_bytes.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        let mut ihdr = Vec::with_capacity(17);
        ihdr.extend_from_slice(b"IHDR");
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
        png_bytes.extend_from_slice(&13u32.to_be_bytes());
        png_bytes.extend_from_slice(&ihdr);
        png_bytes.extend_from_slice(&crc32(&ihdr).to_be_bytes());
        png_bytes
    }

    #[test]
    fn bounded_png_decode_rejects_oversized_headers_without_oom() {
        // 2048x2048 exceeds MAX_ICON_PNG_DIM (1024)
        let icon_bomb = make_png_ihdr_only(2048, 2048);
        let icon_err = decode_png_rgba(&icon_bomb).unwrap_err();
        assert!(
            icon_err.contains("exceed")
                || icon_err.contains("limit")
                || icon_err.contains("Invalid"),
            "unexpected icon error: {icon_err}"
        );

        // 50000x50000 would demand ~10 GiB if allocated unchecked; must fail cleanly
        let photo_bomb = make_png_ihdr_only(50_000, 50_000);
        assert!(decode_png_rgba(&photo_bomb).is_err());
        assert!(crate::color_grade::encode_png_with_metadata(&photo_bomb, "test", "").is_err());
        assert!(crate::color_grade::apply_grade_to_png_bytes(
            &photo_bomb,
            &crate::models::ColorGradeSettings::default(),
            None,
        )
        .is_err());

        // Direct bounds helper validation
        assert!(validate_png_bounds(
            512,
            512,
            512 * 512 * 4,
            MAX_ICON_PNG_DIM,
            MAX_ICON_PNG_BYTES,
            "icon"
        )
        .is_ok());
        assert!(
            validate_png_bounds(0, 512, 0, MAX_ICON_PNG_DIM, MAX_ICON_PNG_BYTES, "icon").is_err()
        );
        assert!(validate_png_bounds(
            1025,
            16,
            1025 * 16 * 4,
            MAX_ICON_PNG_DIM,
            MAX_ICON_PNG_BYTES,
            "icon"
        )
        .is_err());
        assert!(validate_png_bounds(
            1024,
            1024,
            MAX_ICON_PNG_BYTES + 1,
            MAX_ICON_PNG_DIM,
            MAX_ICON_PNG_BYTES,
            "icon"
        )
        .is_err());
    }

    #[test]
    fn list_photos_invalidates_dimension_cache_when_file_changes() {
        fn write_png(path: &Path, w: u32, h: u32, fill: u8) {
            let file = fs::File::create(path).unwrap();
            let mut enc = png::Encoder::new(file, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            let pixels = vec![fill; (w as usize) * (h as usize) * 4];
            writer.write_image_data(&pixels).unwrap();
        }

        let dir = unique_temp_dir("photo_cache_invalidation");
        fs::create_dir_all(&dir).unwrap();
        let png_path = dir.join("Photo_cache_test.png");

        // Initial 4x2 PNG -> populates cache
        write_png(&png_path, 4, 2, 100);
        let first = list_photos(&dir);
        assert_eq!(first.len(), 1);
        assert_eq!((first[0].width, first[0].height), (4, 2));

        // Second call hits cache
        let cached = list_photos(&dir);
        assert_eq!((cached[0].width, cached[0].height), (4, 2));

        // Overwrite with different dimensions & file size -> cache must invalidate
        write_png(&png_path, 16, 10, 200);
        let resized = list_photos(&dir);
        assert_eq!((resized[0].width, resized[0].height), (16, 10));

        // Overwrite with transposed dimensions (10x16, potentially identical byte length) and bumped mtime
        write_png(&png_path, 10, 16, 200);
        let bumped_time = SystemTime::now() + std::time::Duration::from_secs(5);
        fs::File::options()
            .write(true)
            .open(&png_path)
            .unwrap()
            .set_modified(bumped_time)
            .unwrap();
        let transposed = list_photos(&dir);
        assert_eq!((transposed[0].width, transposed[0].height), (10, 16));

        let _ = fs::remove_dir_all(&dir);
    }
}
