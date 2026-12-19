use crate::binary_finder;
use crate::error::{AppError, AppResult};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

const SCRCPY_LATEST_API: &str = "https://api.github.com/repos/Genymobile/scrcpy/releases/latest";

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
        .user_agent("ScrcpyCamStudio/1.0")
        .timeout(Duration::from_secs(300))
        .build()?;

    let resp = client.get(SCRCPY_LATEST_API).send().await?;
    if !resp.status().is_success() {
        return Err(AppError::Message(format!(
            "GitHub release check returned HTTP {}",
            resp.status()
        )));
    }
    let release: GitHubRelease = resp.json().await?;
    let asset = select_windows_asset(&release).cloned().ok_or_else(|| {
        AppError::Message(format!(
            "No Windows x64 zip asset found in release {}",
            release.tag_name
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

    let total_bytes = dl_resp.content_length().or(Some(asset.size));
    let mut downloaded: u64 = 0;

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
            out_file.write_all(&chunk).await?;
            downloaded = downloaded.saturating_add(chunk.len() as u64);
            emit(
                &format!("Downloading {}...", asset.name),
                downloaded,
                total_bytes,
            );
        }
        out_file.flush().await?;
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

fn extract_zip_safely(zip_path: &Path, dest_dir: &Path) -> AppResult<()> {
    let file = fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;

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

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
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

        let out_path = dest_dir.join(rel);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out_file = fs::File::create(&out_path)?;
        io::copy(&mut entry, &mut out_file)?;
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
                },
                GitHubAsset {
                    name: "scrcpy-win32-v4.1.zip".to_string(),
                    browser_download_url: "https://example.com/win32.zip".to_string(),
                    size: 200,
                },
                GitHubAsset {
                    name: "scrcpy-win64-v4.1.zip".to_string(),
                    browser_download_url: "https://example.com/win64.zip".to_string(),
                    size: 300,
                },
            ],
        };
        let picked = select_windows_asset(&release).unwrap();
        assert_eq!(picked.name, "scrcpy-win64-v4.1.zip");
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
}
