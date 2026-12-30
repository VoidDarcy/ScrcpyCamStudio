use crate::models::{AppConfig, ResolvedBinaries};
use crate::platform;
use crate::storage;
use regex::Regex;
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::process::Command;

static FFMPEG_MISSING_CACHED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static OBS_MISSING_CACHED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

type ScrcpyVersionCacheKey = (String, u128, u64);
type ScrcpyVersionCacheMap = std::collections::HashMap<ScrcpyVersionCacheKey, (String, i32, i32)>;
static SCRCPY_VERSION_CACHE: OnceLock<std::sync::Mutex<ScrcpyVersionCacheMap>> = OnceLock::new();

pub fn clear_tool_cache() {
    FFMPEG_MISSING_CACHED.store(false, std::sync::atomic::Ordering::Relaxed);
    OBS_MISSING_CACHED.store(false, std::sync::atomic::Ordering::Relaxed);
    if let Some(cache) = SCRCPY_VERSION_CACHE.get() {
        if let Ok(mut g) = cache.lock() {
            g.clear();
        }
    }
}

pub async fn detect_all(config: &AppConfig) -> ResolvedBinaries {
    let pref_scrcpy = config.scrcpy_path.clone();
    let pref_adb = config.adb_path.clone();
    let pref_ffmpeg = config.ffmpeg_path.clone();
    let pref_obs = config.obs_path.clone();

    let mut res = tokio::task::spawn_blocking(move || {
        let mut inner = ResolvedBinaries {
            scrcpy_major: 0,
            scrcpy_minor: 0,
            ..ResolvedBinaries::default()
        };

        let exe_scrcpy = if cfg!(windows) {
            "scrcpy.exe"
        } else {
            "scrcpy"
        };
        let exe_adb = if cfg!(windows) { "adb.exe" } else { "adb" };
        let exe_ffmpeg = if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        };
        let skip_ffmpeg_scan = pref_ffmpeg.trim().is_empty()
            && FFMPEG_MISSING_CACHED.load(std::sync::atomic::Ordering::Relaxed);
        let skip_obs_scan = pref_obs.trim().is_empty()
            && OBS_MISSING_CACHED.load(std::sync::atomic::Ordering::Relaxed);

        let (scrcpy_path, adb_path, ffmpeg_raw, obs_path) = std::thread::scope(|s| {
            let h_scrcpy_adb = s.spawn(|| {
                let scrcpy = find_tool(exe_scrcpy, &pref_scrcpy, None, &["scrcpy"]);
                let scrcpy_dir = Path::new(&scrcpy).parent().map(Path::to_path_buf);
                let adb = find_tool(
                    exe_adb,
                    &pref_adb,
                    scrcpy_dir.as_deref(),
                    &["scrcpy", "adb", "platform-tools", "android"],
                );
                (scrcpy, scrcpy_dir, adb)
            });
            let h_ffmpeg = s.spawn(|| {
                if skip_ffmpeg_scan {
                    String::new()
                } else {
                    find_tool(exe_ffmpeg, &pref_ffmpeg, None, &["ffmpeg", "yt-dlp"])
                }
            });
            let h_obs = s.spawn(|| {
                if skip_obs_scan {
                    String::new()
                } else {
                    find_obs(&pref_obs)
                }
            });

            let (scrcpy, scrcpy_dir, adb) = h_scrcpy_adb.join().unwrap_or_default();
            let mut ffmpeg = h_ffmpeg.join().unwrap_or_default();
            if ffmpeg.is_empty() {
                if let Some(dir) = scrcpy_dir.as_deref() {
                    let side = dir.join(exe_ffmpeg);
                    if side.is_file() {
                        ffmpeg = side.to_string_lossy().into_owned();
                    }
                }
            }
            if ffmpeg.is_empty() {
                FFMPEG_MISSING_CACHED.store(true, std::sync::atomic::Ordering::Relaxed);
            } else {
                FFMPEG_MISSING_CACHED.store(false, std::sync::atomic::Ordering::Relaxed);
            }
            let obs = h_obs.join().unwrap_or_default();
            if obs.is_empty() {
                OBS_MISSING_CACHED.store(true, std::sync::atomic::Ordering::Relaxed);
            } else {
                OBS_MISSING_CACHED.store(false, std::sync::atomic::Ordering::Relaxed);
            }
            (scrcpy, adb, ffmpeg, obs)
        });

        inner.scrcpy_path = scrcpy_path;
        inner.adb_path = adb_path;
        inner.ffmpeg_path = ffmpeg_raw;
        inner.obs_path = obs_path;
        inner
    })
    .await
    .unwrap_or_default();

    if !res.scrcpy_path.is_empty() && Path::new(&res.scrcpy_path).is_file() {
        let (ver, major, minor) = parse_scrcpy_version(&res.scrcpy_path).await;
        res.scrcpy_version = ver;
        res.scrcpy_major = major;
        res.scrcpy_minor = minor;
    }

    res
}

pub fn find_obs(preferred: &str) -> String {
    if !preferred.trim().is_empty() && Path::new(preferred.trim()).is_file() {
        return preferred.trim().to_string();
    }

    #[cfg(windows)]
    {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(pf) = std::env::var("ProgramFiles") {
            candidates.push(Path::new(&pf).join("obs-studio/bin/64bit/obs64.exe"));
            candidates
                .push(Path::new(&pf).join("Steam/steamapps/common/OBS Studio/bin/64bit/obs64.exe"));
        }
        if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
            candidates.push(Path::new(&pf86).join("obs-studio/bin/64bit/obs64.exe"));
            candidates.push(
                Path::new(&pf86).join("Steam/steamapps/common/OBS Studio/bin/64bit/obs64.exe"),
            );
        }
        if let Some(local) = dirs::data_local_dir() {
            candidates.push(local.join("Programs/obs-studio/bin/64bit/obs64.exe"));
        }
        if let Some(home) = dirs::home_dir() {
            candidates.push(home.join("scoop/apps/obs-studio/current/bin/64bit/obs64.exe"));
        }
        candidates.push(PathBuf::from(r"C:\obs-studio\bin\64bit\obs64.exe"));
        candidates.push(PathBuf::from(r"D:\obs-studio\bin\64bit\obs64.exe"));

        for c in candidates {
            if c.is_file() {
                return c.to_string_lossy().into_owned();
            }
        }

        if let Some(hit) = resolve_from_path("obs64.exe") {
            return hit;
        }
        if let Some(local) = dirs::data_local_dir() {
            let winget = local.join("Microsoft/WinGet/Packages");
            if let Some(hit) = search_directory(&winget, "obs64.exe", 3, &["obs"]) {
                return hit;
            }
        }
    }

    #[cfg(not(windows))]
    {
        if let Some(hit) = resolve_from_path("obs") {
            return hit;
        }
        for c in [
            "/Applications/OBS.app/Contents/MacOS/OBS",
            "/usr/bin/obs",
            "/usr/local/bin/obs",
        ] {
            if Path::new(c).is_file() {
                return c.to_string();
            }
        }
    }

    String::new()
}

pub fn find_tool(
    exe_name: &str,
    preferred: &str,
    sibling_dir: Option<&Path>,
    #[cfg_attr(not(windows), allow(unused_variables))] folder_hints: &[&str],
) -> String {
    if !preferred.trim().is_empty() && Path::new(preferred.trim()).is_file() {
        return preferred.trim().to_string();
    }

    // Check Studio's portable downloaded tools directory first
    let local_tools = storage::default_tools_dir();
    if let Some(hit) = search_directory(&local_tools, exe_name, 2, &[]) {
        return hit;
    }

    if let Some(sib) = sibling_dir {
        let p = sib.join(exe_name);
        if p.is_file() {
            return p.to_string_lossy().into_owned();
        }
    }

    if let Some(hit) = resolve_from_path(exe_name) {
        return hit;
    }

    #[cfg(windows)]
    {
        let mut quick_dirs: Vec<PathBuf> = vec![
            PathBuf::from(r"C:\ProgramData\chocolatey\bin"),
            PathBuf::from(r"C:\scrcpy"),
            PathBuf::from(r"C:\platform-tools"),
            PathBuf::from(r"C:\tools"),
        ];
        if let Some(local) = dirs::data_local_dir() {
            quick_dirs.push(local.join("Microsoft/WinGet/Links"));
            quick_dirs.push(local.join("Android/Sdk/platform-tools"));
        }
        if let Some(home) = dirs::home_dir() {
            quick_dirs.push(home.join("scoop/shims"));
        }
        if let Ok(pf) = std::env::var("ProgramFiles") {
            quick_dirs.push(Path::new(&pf).join("scrcpy"));
        }
        if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
            quick_dirs.push(Path::new(&pf86).join("scrcpy"));
        }

        for d in quick_dirs {
            if let Some(hit) = search_directory(&d, exe_name, 1, &[]) {
                return hit;
            }
        }

        let mut hinted_roots: Vec<PathBuf> = vec![PathBuf::from(r"C:\tools")];
        if let Some(desktop) = dirs::desktop_dir() {
            hinted_roots.push(desktop);
        }
        if let Some(local) = dirs::data_local_dir() {
            hinted_roots.push(local.join("Microsoft/WinGet/Packages"));
        }
        if let Some(home) = dirs::home_dir() {
            hinted_roots.push(home.join("scoop/apps"));
        }
        if let Some(dl) = dirs::download_dir() {
            hinted_roots.push(dl);
        }
        if let Some(docs) = dirs::document_dir() {
            hinted_roots.push(docs);
        }
        if let Ok(pf) = std::env::var("ProgramFiles") {
            hinted_roots.push(PathBuf::from(pf));
        }
        if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
            hinted_roots.push(PathBuf::from(pf86));
        }

        for root in hinted_roots {
            if let Some(hit) = search_directory(&root, exe_name, 3, folder_hints) {
                return hit;
            }
        }
    }

    String::new()
}

fn resolve_from_path(exe_name: &str) -> Option<String> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(exe_name);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

pub fn search_directory(
    dir: &Path,
    exe_name: &str,
    max_depth: i32,
    first_level_hints: &[&str],
) -> Option<String> {
    if max_depth < 0 || !dir.is_dir() {
        return None;
    }

    let direct = dir.join(exe_name);
    if direct.is_file() {
        return Some(direct.to_string_lossy().into_owned());
    }
    if max_depth == 0 {
        return None;
    }

    let Ok(entries) = std::fs::read_dir(dir) else {
        return None;
    };

    for entry in entries.flatten() {
        let sub = entry.path();
        if !sub.is_dir() {
            continue;
        }
        let name_lower = sub
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_lowercase)
            .unwrap_or_default();
        if matches!(
            name_lower.as_str(),
            "node_modules" | ".git" | "$recycle.bin"
        ) {
            continue;
        }
        if !first_level_hints.is_empty()
            && !first_level_hints
                .iter()
                .any(|h| name_lower.contains(&h.to_lowercase()))
        {
            continue;
        }
        if let Some(hit) = search_directory(&sub, exe_name, max_depth - 1, &[]) {
            return Some(hit);
        }
    }

    None
}

async fn parse_scrcpy_version(scrcpy_path: &str) -> (String, i32, i32) {
    static RX_VER: OnceLock<Option<Regex>> = OnceLock::new();

    let cache_key = std::fs::metadata(scrcpy_path).ok().map(|meta| {
        let size = meta.len();
        let mtime_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        (scrcpy_path.to_string(), mtime_nanos, size)
    });
    if let Some(ref key) = cache_key {
        let cache = SCRCPY_VERSION_CACHE
            .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
        if let Ok(guard) = cache.lock() {
            if let Some(hit) = guard.get(key) {
                return hit.clone();
            }
        }
    }

    let mut cmd = Command::new(scrcpy_path);
    cmd.arg("--version").kill_on_drop(true);
    platform::configure_no_window(&mut cmd);

    let Ok(Ok(output)) = tokio::time::timeout(Duration::from_millis(3500), cmd.output()).await
    else {
        return (String::new(), 0, 0);
    };

    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let rx = RX_VER
        .get_or_init(|| Regex::new(r"(?i)scrcpy\s+(\d+)\.(\d+)(?:\.(\d+))?").ok())
        .as_ref();

    if let Some(caps) = rx.and_then(|r| r.captures(&combined)) {
        let maj_str = caps.get(1).map(|m| m.as_str()).unwrap_or("3");
        let min_str = caps.get(2).map(|m| m.as_str()).unwrap_or("0");
        let patch_str = caps
            .get(3)
            .map(|m| format!(".{}", m.as_str()))
            .unwrap_or_default();
        let major = maj_str.parse::<i32>().unwrap_or(0);
        let minor = min_str.parse::<i32>().unwrap_or(0);
        let parsed = (format!("{maj_str}.{min_str}{patch_str}"), major, minor);
        if let Some(key) = cache_key {
            let cache = SCRCPY_VERSION_CACHE
                .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
            if let Ok(mut guard) = cache.lock() {
                guard.insert(key, parsed.clone());
            }
        }
        return parsed;
    }

    (String::new(), 0, 0)
}
