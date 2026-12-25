use crate::binary_finder;
use crate::error::{AppError, AppResult};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, Read as _};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

const SCRCPY_LATEST_API: &str = "https://api.github.com/repos/Genymobile/scrcpy/releases/latest";
const SCRCPY_LATEST_WEB: &str = "https://github.com/Genymobile/scrcpy/releases/latest";
const SCRCPY_RELEASE_DOWNLOAD_BASE: &str = "https://github.com/Genymobile/scrcpy/releases/download";
const MAX_ARCHIVE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_EXTRACT_FILES: usize = 256;
const MAX_EXTRACT_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub stage: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadedScrcpy {
    pub version_tag: String,
    pub scrcpy_path: String,
    pub adb_path: String,
}

#[derive(Debug, Deserialize)]
pub struct GitHubRelease {
    pub tag_name: String,
    pub assets: Vec<GitHubAsset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubAsset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
    #[serde(default)]
    pub digest: Option<String>,
}

pub fn is_allowed_scrcpy_download_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed.contains('@')
        || trimmed.contains("..")
        || trimmed.chars().any(char::is_whitespace)
    {
        return false;
    }
    trimmed.starts_with("https://github.com/Genymobile/scrcpy/")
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

fn parse_sha256_from_sums_txt(sums: &str, filename: &str) -> Option<String> {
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

fn extract_tag_from_release_url(url: &str) -> Option<String> {
    let marker = "https://github.com/Genymobile/scrcpy/releases/tag/";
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

fn format_hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

async fn resolve_release_via_redirect(client: &reqwest::Client) -> AppResult<GitHubRelease> {
    let resp = client.get(SCRCPY_LATEST_WEB).send().await?;
    if !resp.status().is_success() {
        return Err(AppError::Message(format!(
            "Fallback release lookup returned HTTP {}",
            resp.status()
        )));
    }
    let final_url = resp.url().as_str().to_string();
    let tag = extract_tag_from_release_url(&final_url).ok_or_else(|| {
        AppError::Message(
            "Could not resolve latest scrcpy version from GitHub redirect.".to_string(),
        )
    })?;
    let name = format!("scrcpy-win64-{tag}.zip");
    let url = format!("{SCRCPY_RELEASE_DOWNLOAD_BASE}/{tag}/{name}");
    Ok(GitHubRelease {
        tag_name: tag,
        assets: vec![GitHubAsset {
            name,
            browser_download_url: url,
            size: 0,
            digest: None,
        }],
    })
}

async fn fetch_sha256_from_sums(
    client: &reqwest::Client,
    tag_name: &str,
    asset_name: &str,
) -> Option<String> {
    let sums_url = format!("{SCRCPY_RELEASE_DOWNLOAD_BASE}/{tag_name}/SHA256SUMS.txt");
    if !is_allowed_scrcpy_download_url(&sums_url) {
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

pub fn select_windows_asset(release: &GitHubRelease) -> Option<&GitHubAsset> {
    release.assets.iter().find(|a| {
        let lower = a.name.to_lowercase();
        lower.starts_with("scrcpy-win64-") && lower.ends_with(".zip")
    })
}

pub fn safe_relative_entry_path(raw_name: &str, strip_top_prefix: Option<&str>) -> Option<PathBuf> {
    let path = Path::new(raw_name);
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }

    if let Some(prefix) = strip_top_prefix {
        if let Ok(stripped) = clean.strip_prefix(prefix) {
            if stripped.as_os_str().is_empty() {
                return None;
            }
            return Some(stripped.to_path_buf());
        }
    }

    if clean.as_os_str().is_empty() {
        None
    } else {
        Some(clean)
    }
}

pub async fn download_latest_scrcpy(
    install_dir: PathBuf,
    progress_tx: Option<mpsc::UnboundedSender<DownloadProgress>>,
) -> AppResult<DownloadedScrcpy> {
    let emit = |stage: &str, downloaded: u64, total: Option<u64>| {
        if let Some(tx) = &progress_tx {
            let _ = tx.send(DownloadProgress {
                stage: stage.to_string(),
                downloaded_bytes: downloaded,
                total_bytes: total,
            });
        }
    };

    emit("Checking latest official scrcpy release...", 0, None);

    let client = reqwest::Client::builder()
        .https_only(true)
        .user_agent("ScrcpyCamStudio/1.0")
        .timeout(Duration::from_secs(300))
        .build()?;

    let resp = client.get(SCRCPY_LATEST_API).send().await?;
    let release: GitHubRelease = if resp.status().is_success() {
        resp.json().await?
    } else if resp.status().as_u16() == 403 || resp.status().as_u16() == 429 {
        let reset_hint = resp
            .headers()
            .get("x-ratelimit-reset")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<i64>().ok())
            .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
            .map(|dt| format!(" (rate limit resets around {} UTC)", dt.format("%H:%M")))
            .unwrap_or_default();
        emit(
            "GitHub API rate limit hit; using direct HTTPS release redirect...",
            0,
            None,
        );
        resolve_release_via_redirect(&client).await.map_err(|_| {
            AppError::Message(format!(
                "GitHub API rate limit reached{reset_hint}. Please retry shortly or download scrcpy manually from {SCRCPY_LATEST_WEB}"
            ))
        })?
    } else {
        return Err(AppError::Message(format!(
            "GitHub release check returned HTTP {}",
            resp.status()
        )));
    };
    let asset = select_windows_asset(&release).cloned().ok_or_else(|| {
        AppError::Message(format!(
            "No Windows x64 zip asset found in release {}",
            release.tag_name
        ))
    })?;

    if !is_allowed_scrcpy_download_url(&asset.browser_download_url) {
        return Err(AppError::Message(
            "Refused scrcpy download from untrusted or non-HTTPS URL.".to_string(),
        ));
    }
    if asset.size > MAX_ARCHIVE_BYTES {
        return Err(AppError::Message(format!(
            "scrcpy archive exceeds maximum allowed size ({} MB).",
            MAX_ARCHIVE_BYTES / (1024 * 1024)
        )));
    }

    let expected_sha256 = match parse_expected_sha256_from_digest(asset.digest.as_deref()) {
        Some(h) => Some(h),
        None => fetch_sha256_from_sums(&client, &release.tag_name, &asset.name).await,
    };
    let expected_hex = expected_sha256.ok_or_else(|| {
        AppError::Message(format!(
            "Missing SHA-256 checksum for {}; automatic install refused. Download scrcpy manually from {SCRCPY_LATEST_WEB}",
            asset.name
        ))
    })?;

    fs::create_dir_all(&install_dir)?;
    let part_path = install_dir.join(format!("{}.part", asset.name));
    let _ = fs::remove_file(&part_path);

    let dl_resp = client.get(&asset.browser_download_url).send().await?;
    if !dl_resp.status().is_success() {
        return Err(AppError::Message(format!(
            "scrcpy download failed with HTTP {}",
            dl_resp.status()
        )));
    }

    let total_bytes = dl_resp
        .content_length()
        .or_else(|| (asset.size > 0).then_some(asset.size));
    if let Some(len) = total_bytes {
        if len > MAX_ARCHIVE_BYTES {
            return Err(AppError::Message(format!(
                "scrcpy archive exceeds maximum allowed size ({} MB).",
                MAX_ARCHIVE_BYTES / (1024 * 1024)
            )));
        }
    }
    let mut downloaded: u64 = 0;
    let mut hasher = Sha256::new();
    let mut last_emit = std::time::Instant::now();
    let mut last_pct: u8 = 0;

    {
        let mut out_file = tokio::fs::File::create(&part_path).await?;
        let mut stream = dl_resp.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            let chunk = match chunk_res {
                Ok(c) => c,
                Err(e) => {
                    let _ = fs::remove_file(&part_path);
                    return Err(AppError::Http(e));
                }
            };
            downloaded = downloaded.saturating_add(chunk.len() as u64);
            if downloaded > MAX_ARCHIVE_BYTES {
                let _ = fs::remove_file(&part_path);
                return Err(AppError::Message(format!(
                    "scrcpy download exceeded maximum allowed size ({} MB).",
                    MAX_ARCHIVE_BYTES / (1024 * 1024)
                )));
            }
            hasher.update(&chunk);
            if let Err(e) = out_file.write_all(&chunk).await {
                let _ = fs::remove_file(&part_path);
                return Err(AppError::Io(e));
            }
            let pct = total_bytes
                .filter(|&t| t > 0)
                .map(|t| ((downloaded.saturating_mul(100)) / t).min(99) as u8)
                .unwrap_or(0);
            if pct >= last_pct.saturating_add(2) || last_emit.elapsed() >= Duration::from_millis(80)
            {
                last_pct = pct;
                last_emit = std::time::Instant::now();
                emit(
                    &format!("Downloading {}...", asset.name),
                    downloaded,
                    total_bytes,
                );
            }
        }
        out_file.flush().await?;
    }

    if asset.size > 0 && downloaded != asset.size {
        let _ = fs::remove_file(&part_path);
        return Err(AppError::Message(format!(
            "scrcpy download size mismatch (expected {} bytes, got {downloaded}).",
            asset.size
        )));
    }

    emit("Verifying SHA-256 checksum...", downloaded, total_bytes);
    let actual_hex = format_hex_lower(&hasher.finalize());
    if !actual_hex.eq_ignore_ascii_case(&expected_hex) {
        let _ = fs::remove_file(&part_path);
        return Err(AppError::Message(
            "scrcpy archive SHA-256 checksum verification failed; download discarded.".to_string(),
        ));
    }

    emit("Extracting scrcpy tools...", downloaded, total_bytes);

    let part_clone = part_path.clone();
    let dir_clone = install_dir.clone();
    let extract_res =
        tokio::task::spawn_blocking(move || extract_zip_safely(&part_clone, &dir_clone))
            .await
            .map_err(|e| AppError::Message(format!("Extraction task failed: {e}")))?;
    let _ = fs::remove_file(&part_path);
    extract_res?;

    let scrcpy_exe = binary_finder::search_directory(&install_dir, "scrcpy.exe", 2, &[])
        .ok_or_else(|| {
            AppError::Message(
                "Downloaded archive extracted, but scrcpy.exe was not found inside it.".to_string(),
            )
        })?;
    let adb_exe =
        binary_finder::search_directory(&install_dir, "adb.exe", 2, &[]).unwrap_or_default();

    emit(
        &format!("Installed scrcpy {} cleanly!", release.tag_name),
        downloaded,
        total_bytes,
    );

    Ok(DownloadedScrcpy {
        version_tag: release.tag_name,
        scrcpy_path: scrcpy_exe,
        adb_path: adb_exe,
    })
}

fn extract_zip_into_dir(zip_path: &Path, stage_dir: &Path) -> AppResult<()> {
    let file = fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    if archive.len() > MAX_EXTRACT_FILES {
        return Err(AppError::Message(format!(
            "scrcpy archive contains too many entries (max {MAX_EXTRACT_FILES})."
        )));
    }

    // Check if every entry sits inside one common top-level directory (e.g. scrcpy-win64-v4.1/)
    let mut common_top: Option<String> = None;
    let mut all_share_top = true;
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        let Some(rel) = safe_relative_entry_path(entry.name(), None) else {
            all_share_top = false;
            break;
        };
        let Some(first) = rel.components().next().and_then(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        }) else {
            all_share_top = false;
            break;
        };
        match &common_top {
            None => common_top = Some(first.to_string()),
            Some(existing) if existing != first => {
                all_share_top = false;
                break;
            }
            _ => {}
        }
    }

    let strip_prefix = if all_share_top {
        common_top.as_deref()
    } else {
        None
    };

    let mut total_extracted: u64 = 0;
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        if entry
            .unix_mode()
            .is_some_and(|m| (m & 0o170000) == 0o120000)
        {
            continue;
        }
        let Some(enclosed) = entry
            .enclosed_name()
            .map(|p| p.to_string_lossy().into_owned())
        else {
            continue;
        };
        let Some(rel) = safe_relative_entry_path(&enclosed, strip_prefix) else {
            continue;
        };

        let remaining = MAX_EXTRACT_BYTES.saturating_sub(total_extracted);
        if remaining == 0 {
            return Err(AppError::Message(format!(
                "scrcpy archive exceeded extracted size limit ({} MB).",
                MAX_EXTRACT_BYTES / (1024 * 1024)
            )));
        }

        let out_path = stage_dir.join(rel);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out_file = fs::File::create(&out_path)?;
        let mut limited = entry.take(remaining.saturating_add(1));
        let written = io::copy(&mut limited, &mut out_file)?;
        total_extracted = total_extracted.saturating_add(written);
        if total_extracted > MAX_EXTRACT_BYTES {
            let _ = fs::remove_file(&out_path);
            return Err(AppError::Message(format!(
                "scrcpy archive exceeded extracted size limit ({} MB).",
                MAX_EXTRACT_BYTES / (1024 * 1024)
            )));
        }
    }

    Ok(())
}

fn extract_zip_safely(zip_path: &Path, dest_dir: &Path) -> AppResult<()> {
    static STAGE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = STAGE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pid = std::process::id();
    let dir_name = dest_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("scrcpy");
    let stage_dir = dest_dir.with_file_name(format!("{dir_name}.staging.{pid}.{seq}"));
    let backup_dir = dest_dir.with_file_name(format!("{dir_name}.old.{pid}.{seq}"));

    let _ = fs::remove_dir_all(&stage_dir);
    fs::create_dir_all(&stage_dir)?;

    if let Err(err) = extract_zip_into_dir(zip_path, &stage_dir) {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(err);
    }

    let had_dest = dest_dir.exists();
    if had_dest {
        let _ = fs::remove_dir_all(&backup_dir);
        fs::rename(dest_dir, &backup_dir).map_err(|e| {
            let _ = fs::remove_dir_all(&stage_dir);
            AppError::Message(format!("Could not prepare existing tools folder swap: {e}"))
        })?;
    }

    if let Err(e) = fs::rename(&stage_dir, dest_dir) {
        if had_dest {
            let _ = fs::rename(&backup_dir, dest_dir);
        }
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(AppError::Message(format!(
            "Could not finalize extracted tools folder: {e}"
        )));
    }

    if had_dest {
        let _ = fs::remove_dir_all(&backup_dir);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_windows_asset_picks_win64_zip() {
        let release = GitHubRelease {
            tag_name: "v4.1".to_string(),
            assets: vec![
                GitHubAsset {
                    name: "scrcpy-linux-x86_64-v4.1.tar.gz".to_string(),
                    browser_download_url: "https://example.com/linux.tar.gz".to_string(),
                    size: 100,
                    digest: None,
                },
                GitHubAsset {
                    name: "scrcpy-win32-v4.1.zip".to_string(),
                    browser_download_url: "https://example.com/win32.zip".to_string(),
                    size: 200,
                    digest: None,
                },
                GitHubAsset {
                    name: "scrcpy-win64-v4.1.zip".to_string(),
                    browser_download_url: "https://example.com/win64.zip".to_string(),
                    size: 300,
                    digest: None,
                },
            ],
        };
        let picked = select_windows_asset(&release).unwrap();
        assert_eq!(picked.name, "scrcpy-win64-v4.1.zip");
    }

    #[test]
    fn allowlist_and_checksum_parsers_work_strictly() {
        assert!(is_allowed_scrcpy_download_url(
            "https://github.com/Genymobile/scrcpy/releases/download/v3.3/scrcpy-win64-v3.3.zip"
        ));
        assert!(!is_allowed_scrcpy_download_url(
            "http://github.com/Genymobile/scrcpy/releases/download/v3.3/scrcpy-win64-v3.3.zip"
        ));
        assert!(!is_allowed_scrcpy_download_url(
            "https://evil.example/Genymobile/scrcpy/foo.zip"
        ));
        assert!(!is_allowed_scrcpy_download_url(
            "https://github.com/Genymobile/scrcpy/../../other/foo.zip"
        ));

        let fake_hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert_eq!(
            parse_expected_sha256_from_digest(Some(&format!("sha256:{fake_hash}"))).as_deref(),
            Some(fake_hash)
        );
        assert!(parse_expected_sha256_from_digest(Some("md5:abc")).is_none());

        let sums = format!("{fake_hash}  scrcpy-win64-v3.3.zip\n");
        assert_eq!(
            parse_sha256_from_sums_txt(&sums, "scrcpy-win64-v3.3.zip").as_deref(),
            Some(fake_hash)
        );
        assert_eq!(
            extract_tag_from_release_url(
                "https://github.com/Genymobile/scrcpy/releases/tag/v3.3.1"
            )
            .as_deref(),
            Some("v3.3.1")
        );
        assert!(extract_tag_from_release_url(
            "https://github.com/Genymobile/scrcpy/releases/tag/v3.3;evil"
        )
        .is_none());
    }

    #[test]
    fn safe_relative_entry_path_blocks_traversal_and_strips_root() {
        assert!(safe_relative_entry_path("../../evil.exe", None).is_none());
        assert!(safe_relative_entry_path("/etc/passwd", None).is_none());
        assert_eq!(
            safe_relative_entry_path("scrcpy-win64-v4.1/scrcpy.exe", Some("scrcpy-win64-v4.1"))
                .unwrap(),
            PathBuf::from("scrcpy.exe")
        );
    }

    #[test]
    fn extract_zip_safely_preserves_existing_dir_on_corrupt_zip() {
        let base = std::env::temp_dir().join(format!(
            "scrcpy_studio_atomic_zip_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let dest = base.join("scrcpy");
        fs::create_dir_all(&dest).unwrap();
        let sentinel = dest.join("existing.txt");
        fs::write(&sentinel, b"keep-me").unwrap();
        let bad_zip = base.join("corrupt.zip");
        fs::write(&bad_zip, b"not a zip archive").unwrap();

        let res = extract_zip_safely(&bad_zip, &dest);
        assert!(res.is_err());
        assert_eq!(fs::read(&sentinel).unwrap(), b"keep-me");
        let _ = fs::remove_dir_all(&base);
    }
}
