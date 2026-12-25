use crate::platform;
use crate::storage;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;

const APP_LATEST_API: &str =
    "https://api.github.com/repos/VoidDarcy/ScrcpyCamStudio/releases/latest";
const APP_LATEST_WEB: &str = "https://github.com/VoidDarcy/ScrcpyCamStudio/releases/latest";
const APP_RELEASES_URL: &str = "https://github.com/VoidDarcy/ScrcpyCamStudio/releases";
const APP_DOWNLOAD_BASE: &str = "https://github.com/VoidDarcy/ScrcpyCamStudio/releases/download";
const MAX_APP_UPDATE_BYTES: u64 = 64 * 1024 * 1024;
const MIN_APP_UPDATE_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    pub can_self_update: bool,
    pub install_mode: String,
    pub asset_name: String,
    pub asset_size: u64,
    #[serde(default)]
    pub check_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppUpdateProgress {
    pub stage: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: u8,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub digest: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ReleaseMeta {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

#[derive(Debug, PartialEq, Eq)]
struct ParsedSemver {
    major: u32,
    minor: u32,
    patch: u32,
    pre: Vec<String>,
}

fn parse_semver(s: &str) -> ParsedSemver {
    let clean = s
        .trim()
        .trim_start_matches(['v', 'V'])
        .split('+')
        .next()
        .unwrap_or("");
    let (core, pre_str) = clean.split_once('-').unwrap_or((clean, ""));
    let mut it = core.split('.');
    let major = it.next().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let minor = it.next().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let patch = it.next().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let pre = if pre_str.is_empty() {
        Vec::new()
    } else {
        pre_str
            .split('.')
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect()
    };
    ParsedSemver {
        major,
        minor,
        patch,
        pre,
    }
}

fn compare_pre_ident(a: &str, b: &str) -> std::cmp::Ordering {
    match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(na), Ok(nb)) => na.cmp(&nb),
        (Ok(_), Err(_)) => std::cmp::Ordering::Less,
        (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
        (Err(_), Err(_)) => a.cmp(b),
    }
}

pub fn is_newer_semver(current: &str, candidate: &str) -> bool {
    let cur = parse_semver(current);
    let cand = parse_semver(candidate);
    let core_cmp = (cand.major, cand.minor, cand.patch).cmp(&(cur.major, cur.minor, cur.patch));
    if core_cmp != std::cmp::Ordering::Equal {
        return core_cmp == std::cmp::Ordering::Greater;
    }
    match (cur.pre.is_empty(), cand.pre.is_empty()) {
        (true, true) => false,
        (false, true) => true,
        (true, false) => false,
        (false, false) => {
            for (ca, cb) in cur.pre.iter().zip(cand.pre.iter()) {
                let ord = compare_pre_ident(cb, ca);
                if ord != std::cmp::Ordering::Equal {
                    return ord == std::cmp::Ordering::Greater;
                }
            }
            cand.pre.len() > cur.pre.len()
        }
    }
}

pub fn is_installed_setup_mode() -> bool {
    #[cfg(windows)]
    {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                return dir.join("unins000.exe").is_file();
            }
        }
        false
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn is_allowed_app_download_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed.contains('@')
        || trimmed.contains("..")
        || trimmed.chars().any(char::is_whitespace)
    {
        return false;
    }
    trimmed.starts_with("https://github.com/VoidDarcy/ScrcpyCamStudio/releases/download/")
}

pub fn select_update_asset(assets: &[ReleaseAsset], prefer_setup: bool) -> Option<&ReleaseAsset> {
    let is_setup = |a: &ReleaseAsset| a.name.to_ascii_lowercase().ends_with("-setup.exe");
    let is_portable = |a: &ReleaseAsset| a.name.to_ascii_lowercase().ends_with("-portable.exe");
    if prefer_setup {
        assets
            .iter()
            .find(|a| is_setup(a))
            .or_else(|| assets.iter().find(|a| is_portable(a)))
    } else {
        assets
            .iter()
            .find(|a| is_portable(a))
            .or_else(|| assets.iter().find(|a| is_setup(a)))
    }
}

fn parse_expected_sha256_from_digest(digest: Option<&str>) -> Option<String> {
    let raw = digest?.trim();
    let hex = raw
        .strip_prefix("sha256:")
        .or_else(|| raw.strip_prefix("SHA256:"))?;
    if hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(hex.to_ascii_lowercase())
    } else {
        None
    }
}

pub fn parse_sha256_from_sums_txt(sums: &str, filename: &str) -> Option<String> {
    let target = filename.trim().to_ascii_lowercase();
    for line in sums.lines() {
        let mut parts = line.split_whitespace();
        let (Some(hash), Some(name)) = (parts.next(), parts.next()) else {
            continue;
        };
        if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let cleaned = name
            .trim_start_matches('*')
            .trim_start_matches("./")
            .to_ascii_lowercase();
        if cleaned == target {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

async fn fetch_app_sha256_from_sums(
    client: &reqwest::Client,
    tag_name: &str,
    asset_name: &str,
) -> Option<String> {
    let sums_url = format!("{APP_DOWNLOAD_BASE}/{tag_name}/SHA256SUMS.txt");
    if !is_allowed_app_download_url(&sums_url) {
        return None;
    }
    let resp = client.get(&sums_url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let text = resp.text().await.ok()?;
    if text.len() > 256 * 1024 {
        return None;
    }
    parse_sha256_from_sums_txt(&text, asset_name)
}

pub fn verify_sha256_fail_closed(
    expected: Option<&str>,
    actual_hex: &str,
    manual_url: &str,
) -> Result<(), String> {
    let Some(exp) = expected.filter(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()))
    else {
        return Err(format!(
            "Missing SHA-256 checksum for this release; automatic install refused. Download manually from {manual_url}"
        ));
    };
    if !actual_hex.eq_ignore_ascii_case(exp) {
        return Err("SHA-256 verification failed; download discarded.".to_string());
    }
    Ok(())
}

fn format_hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn extract_tag_from_release_url(url: &str) -> Option<String> {
    let marker = "https://github.com/VoidDarcy/ScrcpyCamStudio/releases/tag/";
    let tag = url.trim().strip_prefix(marker)?.trim_end_matches('/');
    if tag.is_empty()
        || !tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return None;
    }
    Some(tag.to_string())
}

fn build_http_client(timeout_secs: u64) -> Result<reqwest::Client, String> {
    let current = env!("CARGO_PKG_VERSION");
    reqwest::Client::builder()
        .https_only(true)
        .user_agent(format!("ScrcpyCamStudio/{current}"))
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .map_err(|e| format!("Could not initialize HTTPS client: {e}"))
}

async fn resolve_release_via_redirect(client: &reqwest::Client) -> Result<ReleaseMeta, String> {
    let resp = client
        .get(APP_LATEST_WEB)
        .send()
        .await
        .map_err(|e| format!("Fallback release check failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "Fallback release lookup returned HTTP {}",
            resp.status()
        ));
    }
    let final_url = resp.url().as_str().to_string();
    let tag = extract_tag_from_release_url(&final_url)
        .ok_or_else(|| "Could not determine latest version from GitHub redirect.".to_string())?;
    let setup_name = format!("ScrcpyCamStudio-{tag}-Setup.exe");
    let portable_name = format!("ScrcpyCamStudio-{tag}-Portable.exe");
    Ok(ReleaseMeta {
        html_url: final_url,
        assets: vec![
            ReleaseAsset {
                browser_download_url: format!("{APP_DOWNLOAD_BASE}/{tag}/{setup_name}"),
                name: setup_name,
                size: 0,
                digest: None,
            },
            ReleaseAsset {
                browser_download_url: format!("{APP_DOWNLOAD_BASE}/{tag}/{portable_name}"),
                name: portable_name,
                size: 0,
                digest: None,
            },
        ],
        tag_name: tag,
    })
}

async fn fetch_latest_release(client: &reqwest::Client) -> Result<ReleaseMeta, String> {
    match client.get(APP_LATEST_API).send().await {
        Ok(resp) if resp.status().is_success() => resp
            .json::<ReleaseMeta>()
            .await
            .map_err(|e| format!("Invalid GitHub release metadata: {e}")),
        Ok(resp) if matches!(resp.status().as_u16(), 403 | 429) => {
            resolve_release_via_redirect(client).await
        }
        Ok(resp) => Err(format!(
            "GitHub release check returned HTTP {}",
            resp.status()
        )),
        Err(e) => Err(format!("Could not reach GitHub Releases: {e}")),
    }
}

pub async fn check_latest_update() -> AppUpdateInfo {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let prefer_setup = is_installed_setup_mode();
    let install_mode = if prefer_setup { "setup" } else { "portable" }.to_string();
    let none_info = |err: Option<String>| AppUpdateInfo {
        current_version: current.clone(),
        latest_version: current.clone(),
        has_update: false,
        release_url: APP_RELEASES_URL.to_string(),
        can_self_update: false,
        install_mode: install_mode.clone(),
        asset_name: String::new(),
        asset_size: 0,
        check_error: err,
    };

    let client = match build_http_client(8) {
        Ok(c) => c,
        Err(e) => return none_info(Some(e)),
    };
    let rel = match fetch_latest_release(&client).await {
        Ok(r) => r,
        Err(e) => return none_info(Some(e)),
    };

    let safe_url = if rel
        .html_url
        .starts_with("https://github.com/VoidDarcy/ScrcpyCamStudio/")
    {
        rel.html_url.clone()
    } else {
        APP_RELEASES_URL.to_string()
    };
    let has_update = is_newer_semver(&current, &rel.tag_name);
    let selected = select_update_asset(&rel.assets, prefer_setup)
        .filter(|a| is_allowed_app_download_url(&a.browser_download_url));
    let can_self_update = cfg!(windows) && has_update && selected.is_some();

    AppUpdateInfo {
        current_version: current,
        latest_version: rel.tag_name.trim_start_matches(['v', 'V']).to_string(),
        has_update,
        release_url: safe_url,
        can_self_update,
        install_mode,
        asset_name: selected.map(|a| a.name.clone()).unwrap_or_default(),
        asset_size: selected.map_or(0, |a| a.size),
        check_error: None,
    }
}

/// Removes stale installers, staged update executables, helper copies, `.part`/`.tmp`/`.old`
/// backups, and orphaned tool download fragments so old files never accumulate on disk.
pub fn cleanup_stale_updates_in_dir(
    updates_dir: &Path,
    exe_dir: Option<&Path>,
    tools_dir: Option<&Path>,
) -> usize {
    let mut removed = 0usize;

    if let Ok(entries) = fs::read_dir(updates_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let lower = p
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            if (lower.ends_with(".exe")
                || lower.ends_with(".part")
                || lower.ends_with(".tmp")
                || lower.ends_with(".old")
                || lower.ends_with(".cmd"))
                && fs::remove_file(&p).is_ok()
            {
                removed += 1;
            }
        }
    }

    if let Some(dir) = exe_dir {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let lower = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default();
                if lower.ends_with(".old") && fs::remove_file(&p).is_ok() {
                    removed += 1;
                }
            }
        }
    }

    if let Some(dir) = tools_dir {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let lower = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default();
                if lower.ends_with(".part") && fs::remove_file(&p).is_ok() {
                    removed += 1;
                }
            }
        }
    }

    removed
}

pub fn cleanup_stale_updates_with_retries() {
    let updates_dir = storage::updates_dir();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let tools_dir = storage::default_tools_dir();

    for attempt in 0..5 {
        let _ = cleanup_stale_updates_in_dir(&updates_dir, exe_dir.as_deref(), Some(&tools_dir));
        let still_dirty = fs::read_dir(&updates_dir)
            .ok()
            .is_some_and(|it| it.flatten().any(|e| e.path().is_file()));
        if !still_dirty || attempt == 4 {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

pub async fn download_and_stage_update<F>(mut on_progress: F) -> Result<(PathBuf, bool), String>
where
    F: FnMut(AppUpdateProgress),
{
    if !cfg!(windows) {
        return Err(
            "1-click in-app self-update is currently supported on Windows only.".to_string(),
        );
    }

    let updates_dir = storage::updates_dir();
    let _ = cleanup_stale_updates_in_dir(&updates_dir, None, None);

    on_progress(AppUpdateProgress {
        stage: "Checking latest release...".to_string(),
        downloaded_bytes: 0,
        total_bytes: None,
        percent: 0,
    });

    let client = build_http_client(120)?;
    let rel = fetch_latest_release(&client).await?;
    let current = env!("CARGO_PKG_VERSION");
    if !is_newer_semver(current, &rel.tag_name) {
        return Err(format!("Already up to date (v{current})."));
    }

    let prefer_setup = is_installed_setup_mode();
    let asset = select_update_asset(&rel.assets, prefer_setup)
        .ok_or_else(|| "Latest release does not include a Windows executable.".to_string())?;
    if !is_allowed_app_download_url(&asset.browser_download_url) {
        return Err("Refused update download from untrusted or non-HTTPS URL.".to_string());
    }
    if asset.size > MAX_APP_UPDATE_BYTES {
        return Err(format!(
            "Update file exceeds maximum allowed size ({} MB).",
            MAX_APP_UPDATE_BYTES / (1024 * 1024)
        ));
    }

    let is_setup_asset = asset.name.to_ascii_lowercase().ends_with("-setup.exe");
    let expected_sha256 = match parse_expected_sha256_from_digest(asset.digest.as_deref()) {
        Some(h) => Some(h),
        None => fetch_app_sha256_from_sums(&client, &rel.tag_name, &asset.name).await,
    };
    if expected_sha256.is_none() {
        return Err(format!(
            "Missing SHA-256 checksum for {}; automatic install refused. Download manually from {APP_LATEST_WEB}",
            asset.name
        ));
    }

    let part_path = updates_dir.join("update.part");
    let staged_path = updates_dir.join("staged_update.exe");
    let _ = fs::remove_file(&part_path);
    let _ = fs::remove_file(&staged_path);

    let resp = client
        .get(&asset.browser_download_url)
        .send()
        .await
        .map_err(|e| format!("Update download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Update download returned HTTP {}", resp.status()));
    }

    let total_bytes = resp
        .content_length()
        .or_else(|| (asset.size > 0).then_some(asset.size));
    if let Some(len) = total_bytes {
        if len > MAX_APP_UPDATE_BYTES {
            return Err(format!(
                "Update download exceeds maximum allowed size ({} MB).",
                MAX_APP_UPDATE_BYTES / (1024 * 1024)
            ));
        }
    }

    let mut downloaded: u64 = 0;
    let mut hasher = Sha256::new();
    let mut last_emit = Instant::now();
    let mut last_pct: u8 = 0;

    {
        let mut out_file = tokio::fs::File::create(&part_path)
            .await
            .map_err(|e| format!("Could not create temp update file: {e}"))?;
        let mut stream = resp.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            let chunk = match chunk_res {
                Ok(c) => c,
                Err(e) => {
                    let _ = fs::remove_file(&part_path);
                    return Err(format!("Update download interrupted: {e}"));
                }
            };
            downloaded = downloaded.saturating_add(chunk.len() as u64);
            if downloaded > MAX_APP_UPDATE_BYTES {
                let _ = fs::remove_file(&part_path);
                return Err(format!(
                    "Update download exceeded maximum allowed size ({} MB).",
                    MAX_APP_UPDATE_BYTES / (1024 * 1024)
                ));
            }
            hasher.update(&chunk);
            if let Err(e) = out_file.write_all(&chunk).await {
                let _ = fs::remove_file(&part_path);
                return Err(format!("Failed writing update file: {e}"));
            }
            let pct = total_bytes
                .filter(|&t| t > 0)
                .map(|t| ((downloaded.saturating_mul(100)) / t).min(99) as u8)
                .unwrap_or(0);
            if pct >= last_pct.saturating_add(2) || last_emit.elapsed() >= Duration::from_millis(80)
            {
                last_pct = pct;
                last_emit = Instant::now();
                on_progress(AppUpdateProgress {
                    stage: format!("Downloading {}%...", pct),
                    downloaded_bytes: downloaded,
                    total_bytes,
                    percent: pct,
                });
            }
        }
        out_file
            .flush()
            .await
            .map_err(|e| format!("Failed finalizing update file: {e}"))?;
    }

    on_progress(AppUpdateProgress {
        stage: "Verifying update integrity...".to_string(),
        downloaded_bytes: downloaded,
        total_bytes,
        percent: 99,
    });

    if downloaded < MIN_APP_UPDATE_BYTES {
        let _ = fs::remove_file(&part_path);
        return Err("Downloaded update file is unexpectedly small and was discarded.".to_string());
    }
    if asset.size > 0 && downloaded != asset.size {
        let _ = fs::remove_file(&part_path);
        return Err(format!(
            "Update size mismatch (expected {} bytes, got {downloaded}).",
            asset.size
        ));
    }

    // Verify Windows PE signature (`MZ`)
    let mut header = [0u8; 2];
    let pe_ok = fs::File::open(&part_path)
        .and_then(|mut f| f.read_exact(&mut header))
        .is_ok()
        && &header == b"MZ";
    if !pe_ok {
        let _ = fs::remove_file(&part_path);
        return Err("Downloaded file is not a valid Windows executable.".to_string());
    }

    let actual_hex = format_hex_lower(&hasher.finalize());
    if let Err(err) =
        verify_sha256_fail_closed(expected_sha256.as_deref(), &actual_hex, APP_LATEST_WEB)
    {
        let _ = fs::remove_file(&part_path);
        return Err(err);
    }

    fs::rename(&part_path, &staged_path).map_err(|e| {
        let _ = fs::remove_file(&part_path);
        format!("Could not stage update executable: {e}")
    })?;

    Ok((staged_path, is_setup_asset))
}

pub fn spawn_self_update_helper(staged_exe: &Path, is_setup_asset: bool) -> Result<(), String> {
    let target_exe = std::env::current_exe()
        .map_err(|e| format!("Could not resolve current executable path: {e}"))?;
    let pid_str = std::process::id().to_string();
    let target_str = target_exe.to_string_lossy().into_owned();

    if is_setup_asset {
        let helper_path = storage::updates_dir().join("updater_helper.exe");
        let _ = fs::remove_file(&helper_path);
        fs::copy(&target_exe, &helper_path)
            .map_err(|e| format!("Could not prepare update helper: {e}"))?;

        let staged_str = staged_exe.to_string_lossy().into_owned();
        let mut cmd = Command::new(&helper_path);
        cmd.args(["--apply-setup-update", &pid_str, &staged_str, &target_str]);
        platform::configure_std_no_window(&mut cmd);
        cmd.spawn()
            .map_err(|e| format!("Could not launch update installer helper: {e}"))?;
    } else {
        let mut cmd = Command::new(staged_exe);
        cmd.args(["--apply-portable-update", &pid_str, &target_str]);
        platform::configure_std_no_window(&mut cmd);
        cmd.spawn()
            .map_err(|e| format!("Could not launch portable update helper: {e}"))?;
    }

    Ok(())
}

fn is_exe_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
}

fn wait_until_file_writable(path: &Path, timeout: Duration) -> bool {
    std::thread::sleep(Duration::from_millis(350));
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if !path.exists() {
            return true;
        }
        if OpenOptions::new().write(true).open(path).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    false
}

/// Replaces `target_exe` with `new_exe` via a temporary `.old` rename backup,
/// restoring the backup on copy failure and removing the `.old` backup immediately.
pub fn replace_executable_atomically(new_exe: &Path, target_exe: &Path) -> Result<(), String> {
    let mut backup_os = target_exe.as_os_str().to_os_string();
    backup_os.push(".old");
    let backup_path = PathBuf::from(backup_os);
    let _ = fs::remove_file(&backup_path);

    let had_existing = target_exe.exists();
    if had_existing {
        fs::rename(target_exe, &backup_path)
            .map_err(|e| format!("Could not move old executable aside: {e}"))?;
    }

    if let Err(e) = fs::copy(new_exe, target_exe) {
        if had_existing {
            let _ = fs::rename(&backup_path, target_exe);
        }
        return Err(format!("Could not copy new executable into place: {e}"));
    }

    let _ = fs::remove_file(&backup_path);
    Ok(())
}

pub fn run_apply_portable_update(_parent_pid: u32, target_exe: &Path) -> Result<(), String> {
    if !is_exe_path(target_exe) {
        return Err("Refused portable update: target is not an .exe file.".to_string());
    }
    let current_exe = std::env::current_exe()
        .map_err(|e| format!("Could not determine staged executable path: {e}"))?;
    if !wait_until_file_writable(target_exe, Duration::from_secs(15)) {
        return Err("Timed out waiting for previous app instance to exit.".to_string());
    }

    replace_executable_atomically(&current_exe, target_exe)?;

    let mut relaunch = Command::new(target_exe);
    if let Some(dir) = target_exe.parent() {
        relaunch.current_dir(dir);
    }
    let _ = relaunch.spawn();
    Ok(())
}

pub fn run_apply_setup_update(
    _parent_pid: u32,
    setup_exe: &Path,
    target_exe: &Path,
) -> Result<(), String> {
    if !is_exe_path(setup_exe) || !is_exe_path(target_exe) {
        return Err("Refused setup update: invalid executable path.".to_string());
    }
    let updates_canon = fs::canonicalize(storage::updates_dir())
        .map_err(|e| format!("Could not resolve updates folder: {e}"))?;
    let setup_canon = fs::canonicalize(setup_exe)
        .map_err(|e| format!("Could not locate staged installer: {e}"))?;
    if !setup_canon.starts_with(&updates_canon) {
        return Err("Refused setup update outside the updates folder.".to_string());
    }

    let _ = wait_until_file_writable(target_exe, Duration::from_secs(15));

    let mut inst = Command::new(&setup_canon);
    inst.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"]);
    let status = inst.status();
    // Always delete the downloaded installer immediately so old files never pile up
    let _ = fs::remove_file(&setup_canon);

    match status {
        Ok(st) if st.success() => {
            let mut relaunch = Command::new(target_exe);
            if let Some(dir) = target_exe.parent() {
                relaunch.current_dir(dir);
            }
            let _ = relaunch.spawn();
            Ok(())
        }
        Ok(st) => Err(format!("Installer exited with status {st}.")),
        Err(e) => Err(format!("Could not run silent installer: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("scs_updater_test_{label}_{nanos}"));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn url_allowlist_accepts_official_and_rejects_untrusted() {
        assert!(is_allowed_app_download_url(
            "https://github.com/VoidDarcy/ScrcpyCamStudio/releases/download/v1.1.2/ScrcpyCamStudio-v1.1.2-Setup.exe"
        ));
        assert!(!is_allowed_app_download_url(
            "http://github.com/VoidDarcy/ScrcpyCamStudio/releases/download/v1.1.2/a.exe"
        ));
        assert!(!is_allowed_app_download_url(
            "https://evil.example/VoidDarcy/ScrcpyCamStudio/releases/download/v1.1.2/a.exe"
        ));
        assert!(!is_allowed_app_download_url(
            "https://github.com/VoidDarcy/ScrcpyCamStudio/releases/download/v1.1.2/../../evil.exe"
        ));
    }

    #[test]
    fn select_update_asset_picks_setup_or_portable_cleanly() {
        let assets = vec![
            ReleaseAsset {
                name: "ScrcpyCamStudio-v1.1.2-Portable.exe".to_string(),
                browser_download_url: "https://github.com/VoidDarcy/ScrcpyCamStudio/releases/download/v1.1.2/ScrcpyCamStudio-v1.1.2-Portable.exe".to_string(),
                size: 9_000_000,
                digest: None,
            },
            ReleaseAsset {
                name: "ScrcpyCamStudio-v1.1.2-Setup.exe".to_string(),
                browser_download_url: "https://github.com/VoidDarcy/ScrcpyCamStudio/releases/download/v1.1.2/ScrcpyCamStudio-v1.1.2-Setup.exe".to_string(),
                size: 5_000_000,
                digest: None,
            },
        ];

        assert_eq!(
            select_update_asset(&assets, true).map(|a| a.name.as_str()),
            Some("ScrcpyCamStudio-v1.1.2-Setup.exe")
        );
        assert_eq!(
            select_update_asset(&assets, false).map(|a| a.name.as_str()),
            Some("ScrcpyCamStudio-v1.1.2-Portable.exe")
        );
    }

    #[test]
    fn cleanup_stale_updates_removes_old_files_without_pileup() {
        let root = make_temp_dir("cleanup");
        let updates = root.join("updates");
        let exe_dir = root.join("app");
        let tools = root.join("tools");
        let _ = fs::create_dir_all(&updates);
        let _ = fs::create_dir_all(&exe_dir);
        let _ = fs::create_dir_all(&tools);

        let _ = fs::write(updates.join("staged_update.exe"), b"old");
        let _ = fs::write(updates.join("updater_helper.exe"), b"old");
        let _ = fs::write(updates.join("update.part"), b"old");
        let _ = fs::write(exe_dir.join("ScrcpyCamStudio.exe.old"), b"old");
        let _ = fs::write(exe_dir.join("ScrcpyCamStudio.exe"), b"keep");
        let _ = fs::write(tools.join("scrcpy.zip.part"), b"old");
        let _ = fs::write(tools.join("scrcpy.exe"), b"keep");

        let removed = cleanup_stale_updates_in_dir(&updates, Some(&exe_dir), Some(&tools));
        assert_eq!(removed, 5);
        assert!(exe_dir.join("ScrcpyCamStudio.exe").is_file());
        assert!(tools.join("scrcpy.exe").is_file());
        assert!(!updates.join("staged_update.exe").exists());
        assert!(!updates.join("updater_helper.exe").exists());
        assert!(!updates.join("update.part").exists());
        assert!(!exe_dir.join("ScrcpyCamStudio.exe.old").exists());
        assert!(!tools.join("scrcpy.zip.part").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn replace_executable_atomically_swaps_and_deletes_old_backup() {
        let root = make_temp_dir("swap");
        let new_exe = root.join("staged_update.exe");
        let target_exe = root.join("ScrcpyCamStudio.exe");
        let _ = fs::write(&new_exe, b"MZ-new-binary");
        let _ = fs::write(&target_exe, b"MZ-old-binary");

        assert!(replace_executable_atomically(&new_exe, &target_exe).is_ok());
        assert_eq!(fs::read(&target_exe).unwrap_or_default(), b"MZ-new-binary");
        assert!(!root.join("ScrcpyCamStudio.exe.old").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn run_apply_portable_update_rejects_non_exe_target() {
        let err = run_apply_portable_update(0, Path::new("not_an_exe.txt"));
        assert!(err.is_err());
        assert!(
            err.err().unwrap_or_default().contains("not an .exe"),
            "expected non-.exe rejection message"
        );
    }

    #[test]
    fn run_apply_setup_update_rejects_outside_updates_dir_without_deleting() {
        let root = make_temp_dir("outside_setup");
        let outside_exe = root.join("outside.exe");
        let target_exe = root.join("target.exe");
        let _ = fs::write(&outside_exe, b"MZ-outside");
        let _ = fs::create_dir_all(storage::updates_dir());

        let err = run_apply_setup_update(0, &outside_exe, &target_exe);
        assert!(err.is_err());
        assert!(
            err.err()
                .unwrap_or_default()
                .contains("outside the updates folder"),
            "expected path-confinement rejection message"
        );
        assert!(
            outside_exe.is_file(),
            "refused external file must not be deleted"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn is_newer_semver_handles_prerelease_precedence() {
        assert!(is_newer_semver("1.2.0-alpha", "1.2.0-beta"));
        assert!(is_newer_semver("1.2.0-beta.1", "1.2.0-beta.2"));
        assert!(is_newer_semver("1.2.0-beta.2", "1.2.0-beta.10"));
        assert!(is_newer_semver("1.2.0-beta.1", "1.2.0"));
        assert!(!is_newer_semver("1.2.0", "1.2.0-beta.1"));
        assert!(!is_newer_semver("1.2.0", "1.2.0+build.5"));
        assert!(is_newer_semver("1.1.2", "v1.2.0-rc.1"));
    }

    #[test]
    fn sums_parser_and_fail_closed_verifier_reject_missing_or_mismatch() {
        let hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let wrong = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
        let sums = format!("{hash}  ScrcpyCamStudio-v1.2.0-Portable.exe\n");
        assert_eq!(
            parse_sha256_from_sums_txt(&sums, "ScrcpyCamStudio-v1.2.0-Portable.exe").as_deref(),
            Some(hash)
        );
        assert!(parse_sha256_from_sums_txt(&sums, "other.exe").is_none());
        assert!(verify_sha256_fail_closed(Some(hash), hash, APP_LATEST_WEB).is_ok());
        assert!(verify_sha256_fail_closed(Some(hash), wrong, APP_LATEST_WEB).is_err());
        let missing = verify_sha256_fail_closed(None, hash, APP_LATEST_WEB)
            .err()
            .unwrap_or_default();
        assert!(missing.contains(APP_LATEST_WEB));
    }
}
