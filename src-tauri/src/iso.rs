use crate::events::{emit_log, emit_progress, format_bytes, InstallProgressEvent};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;
use tauri::AppHandle;

pub const DEFAULT_GITHUB_REPO: &str = "ndaju/AliTV-OS-Installer";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IsoInfo {
    pub path: String,
    pub filename: String,
    pub version: String,
    pub size_bytes: u64,
    pub size_human: String,
    pub expected_sha256: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseIsoInfo {
    pub available: bool,
    pub repo: String,
    pub tag_name: Option<String>,
    pub release_name: Option<String>,
    pub published_at: Option<String>,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
    pub size_bytes: Option<u64>,
    pub size_human: Option<String>,
    pub expected_sha256: Option<String>,
    pub html_url: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifyResult {
    pub path: String,
    pub computed_sha256: String,
    pub expected_sha256: Option<String>,
    pub matched: Option<bool>,
    pub size_bytes: u64,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: Option<String>,
    name: Option<String>,
    published_at: Option<String>,
    html_url: Option<String>,
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    size: u64,
    browser_download_url: String,
}

/// Parses `AliTV-<major>.<minor>[.<patch>]-x86_64-UEFI.iso` into `(major, minor, patch)`.
pub fn parse_alitv_semver(filename: &str) -> Option<(u32, u32, u32)> {
    let lower = filename.to_ascii_lowercase();
    if !lower.starts_with("alitv-") || !lower.ends_with("-x86_64-uefi.iso") {
        return None;
    }
    let version_part = &filename["AliTV-".len()..filename.len() - "-x86_64-UEFI.iso".len()];
    let parts: Vec<&str> = version_part.split('.').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let major = parts[0].parse::<u32>().ok()?;
    let minor = parts[1].parse::<u32>().ok()?;
    let patch = if parts.len() == 3 {
        parts[2].parse::<u32>().ok()?
    } else {
        0
    };
    Some((major, minor, patch))
}

fn format_semver(v: (u32, u32, u32)) -> String {
    if v.2 == 0 {
        format!("{}.{}", v.0, v.1)
    } else {
        format!("{}.{}.{}", v.0, v.1, v.2)
    }
}

/// Parses a `SHA256SUMS.txt` file content to find the hash for `target_filename`.
pub fn parse_sha256sums_for_file(content: &str, target_filename: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let fname = parts.next()?.trim_start_matches('*');
        if hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
            && fname.eq_ignore_ascii_case(target_filename)
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Looks up expected SHA-256 from `SHA256SUMS.txt` next to the ISO.
pub fn lookup_expected_sha256(iso_path: &Path) -> Option<String> {
    let filename = iso_path.file_name()?.to_str()?;
    let parent = iso_path.parent()?;
    let sums_path = parent.join("SHA256SUMS.txt");
    if sums_path.is_file() {
        if let Ok(content) = fs::read_to_string(&sums_path) {
            if let Some(hash) = parse_sha256sums_for_file(&content, filename) {
                return Some(hash);
            }
        }
    }
    None
}

/// Builds an `IsoInfo` from any local ISO path.
pub fn inspect_iso_path(path: &Path, source: &str) -> Result<IsoInfo, String> {
    let meta = fs::metadata(path)
        .map_err(|e| format!("ISO dosyası okunamadı ({}): {}", path.display(), e))?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(format!("Geçersiz veya boş ISO dosyası: {}", path.display()));
    }
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("AliTV.iso")
        .to_string();
    let version = parse_alitv_semver(&filename)
        .map(format_semver)
        .unwrap_or_else(|| "Özel".to_string());
    let expected_sha256 = lookup_expected_sha256(path);
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let clean_path = strip_verbatim_prefix(&canonical);

    Ok(IsoInfo {
        path: clean_path,
        filename,
        version,
        size_bytes: meta.len(),
        size_human: format_bytes(meta.len()),
        expected_sha256,
        source: source.to_string(),
    })
}

fn strip_verbatim_prefix(path: &Path) -> String {
    let s = path.to_string_lossy().to_string();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        stripped.to_string()
    } else {
        s
    }
}

fn candidate_iso_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();

    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("AliTV-ISO"));
        if let Some(p1) = cwd.parent() {
            dirs.push(p1.join("AliTV-ISO"));
            if let Some(p2) = p1.parent() {
                dirs.push(p2.join("AliTV-ISO"));
            }
        }
        dirs.push(cwd);
    }

    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent();
        for _ in 0..5 {
            if let Some(dir) = cur {
                dirs.push(dir.join("AliTV-ISO"));
                cur = dir.parent();
            } else {
                break;
            }
        }
    }

    if let Ok(profile) = std::env::var("USERPROFILE") {
        dirs.push(PathBuf::from(profile).join("Downloads"));
    }

    // Deduplicate while preserving priority order
    let mut unique = Vec::new();
    for d in dirs {
        if d.is_dir() && !unique.contains(&d) {
            unique.push(d);
        }
    }
    unique
}

/// Detects the highest-semver `AliTV-*-x86_64-UEFI.iso` across `../AliTV-ISO`, cwd, and Downloads.
pub fn detect_latest_local_iso() -> Option<IsoInfo> {
    detect_latest_iso_in_dirs(&candidate_iso_dirs())
}

pub fn detect_latest_iso_in_dirs(dirs: &[PathBuf]) -> Option<IsoInfo> {
    let mut best: Option<((u32, u32, u32), PathBuf)> = None;

    for dir in dirs {
        let entries = match fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let fname = match path.file_name().and_then(|s| s.to_str()) {
                Some(f) => f,
                None => continue,
            };
            if let Some(ver) = parse_alitv_semver(fname) {
                let replace = match &best {
                    None => true,
                    Some((best_ver, _)) => ver > *best_ver,
                };
                if replace {
                    best = Some((ver, path));
                }
            }
        }
    }

    let (_, best_path) = best?;
    inspect_iso_path(&best_path, "local").ok()
}

/// Queries GitHub Releases API for the latest AliTV ISO asset + optional `SHA256SUMS.txt`.
/// Gracefully returns `available: false` if offline or if no release is published yet.
pub async fn fetch_latest_release_info(repo: Option<String>) -> Result<ReleaseIsoInfo, String> {
    let repo_name = repo
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_GITHUB_REPO.to_string());

    let url = format!("https://api.github.com/repos/{}/releases/latest", repo_name);
    let client = reqwest::Client::builder()
        .user_agent("AliTV-OS-Installer/2.1.0")
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| format!("HTTP istemcisi oluşturulamadı: {}", e))?;

    let resp = match client.get(&url).send().await {
        Ok(r) => r,
        Err(_) => {
            return Ok(ReleaseIsoInfo {
                available: false,
                repo: repo_name,
                tag_name: None,
                release_name: None,
                published_at: None,
                asset_name: None,
                download_url: None,
                size_bytes: None,
                size_human: None,
                expected_sha256: None,
                html_url: None,
                message: "GitHub'a bağlanılamadı (çevrimdışı veya ağ hatası). Yerel ISO dosyasını kullanabilirsiniz.".to_string(),
            });
        }
    };

    if resp.status().as_u16() == 404 {
        return Ok(ReleaseIsoInfo {
            available: false,
            repo: repo_name,
            tag_name: None,
            release_name: None,
            published_at: None,
            asset_name: None,
            download_url: None,
            size_bytes: None,
            size_human: None,
            expected_sha256: None,
            html_url: None,
            message: "GitHub deposunda henüz yayınlanmış bir ISO sürümü yok. Yerel ISO dosyasını kullanabilirsiniz.".to_string(),
        });
    }

    if !resp.status().is_success() {
        return Ok(ReleaseIsoInfo {
            available: false,
            repo: repo_name,
            tag_name: None,
            release_name: None,
            published_at: None,
            asset_name: None,
            download_url: None,
            size_bytes: None,
            size_human: None,
            expected_sha256: None,
            html_url: None,
            message: format!(
                "GitHub API yanıt vermedi (HTTP {}). Yerel ISO dosyasını kullanabilirsiniz.",
                resp.status().as_u16()
            ),
        });
    }

    let release: GithubRelease = resp
        .json()
        .await
        .map_err(|e| format!("GitHub sürüm verisi okunamadı: {}", e))?;

    let iso_asset = release
        .assets
        .iter()
        .find(|a| a.name.to_ascii_lowercase().ends_with(".iso"));

    let Some(asset) = iso_asset else {
        return Ok(ReleaseIsoInfo {
            available: false,
            repo: repo_name,
            tag_name: release.tag_name,
            release_name: release.name,
            published_at: release.published_at,
            asset_name: None,
            download_url: None,
            size_bytes: None,
            size_human: None,
            expected_sha256: None,
            html_url: release.html_url,
            message: "Son GitHub sürümünde .iso dosyası bulunamadı. Yerel ISO dosyasını kullanabilirsiniz.".to_string(),
        });
    };

    // Optionally fetch SHA256SUMS.txt asset if attached to the release
    let mut expected_sha256 = None;
    if let Some(sums_asset) = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"))
    {
        if let Ok(sums_resp) = client.get(&sums_asset.browser_download_url).send().await {
            if sums_resp.status().is_success() {
                if let Ok(text) = sums_resp.text().await {
                    expected_sha256 = parse_sha256sums_for_file(&text, &asset.name);
                }
            }
        }
    }

    Ok(ReleaseIsoInfo {
        available: true,
        repo: repo_name,
        tag_name: release.tag_name,
        release_name: release.name,
        published_at: release.published_at,
        asset_name: Some(asset.name.clone()),
        download_url: Some(asset.browser_download_url.clone()),
        size_bytes: Some(asset.size),
        size_human: Some(format_bytes(asset.size)),
        expected_sha256,
        html_url: release.html_url,
        message: format!("Güncel sürüm hazır: {}", asset.name),
    })
}

/// Downloads an ISO file with streaming SHA-256 verification and `install-progress` events.
pub async fn download_iso(
    app: &AppHandle,
    url: &str,
    dest_path: &Path,
    expected_sha256: Option<&str>,
) -> Result<IsoInfo, String> {
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("İndirme klasörü oluşturulamadı: {}", e))?;
    }

    emit_log(app, "info", format!("ISO indiriliyor: {}", url));
    let client = reqwest::Client::builder()
        .user_agent("AliTV-OS-Installer/2.1.0")
        .build()
        .map_err(|e| format!("HTTP istemcisi oluşturulamadı: {}", e))?;

    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("İndirme başlatılamadı: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!(
            "İndirme başarısız (HTTP {}).",
            resp.status().as_u16()
        ));
    }

    let total_bytes = resp.content_length().unwrap_or(0);
    let part_path = dest_path.with_extension("iso.part");
    let mut file = File::create(&part_path)
        .map_err(|e| format!("Geçici indirme dosyası açılamadı: {}", e))?;

    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let started = Instant::now();
    let mut last_emit = Instant::now();
    let filename = dest_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("AliTV.iso")
        .to_string();

    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| {
            let _ = fs::remove_file(&part_path);
            format!("İndirme akışı kesildi: {}", e)
        })?;
        file.write_all(&chunk).map_err(|e| {
            let _ = fs::remove_file(&part_path);
            format!("Disk yazma hatası: {}", e)
        })?;
        hasher.update(&chunk);
        downloaded += chunk.len() as u64;

        if last_emit.elapsed().as_millis() >= 150 || downloaded == total_bytes {
            let elapsed = started.elapsed().as_secs_f64().max(0.001);
            let speed_mb = (downloaded as f64 / (1024.0 * 1024.0)) / elapsed;
            let percent = if total_bytes > 0 {
                ((downloaded as f64 / total_bytes as f64) * 100.0).min(100.0)
            } else {
                0.0
            };
            let eta = if total_bytes > downloaded && speed_mb > 0.05 {
                let remaining_mb = (total_bytes - downloaded) as f64 / (1024.0 * 1024.0);
                Some((remaining_mb / speed_mb).ceil() as u64)
            } else {
                None
            };
            emit_progress(
                app,
                InstallProgressEvent {
                    stage: "downloading".to_string(),
                    percent,
                    message: format!("İndiriliyor: {}", filename),
                    bytes_processed: downloaded,
                    bytes_total: total_bytes,
                    speed_mb_per_sec: (speed_mb * 10.0).round() / 10.0,
                    eta_seconds: eta,
                    current_file: Some(filename.clone()),
                    dry_run: false,
                },
            );
            last_emit = Instant::now();
        }
    }

    file.flush().map_err(|e| format!("Dosya tamamlanamadı: {}", e))?;
    drop(file);

    let computed = hex::encode(hasher.finalize());
    if let Some(expected) = expected_sha256 {
        let exp_clean = expected.trim().to_ascii_lowercase();
        if !exp_clean.is_empty() && computed != exp_clean {
            let _ = fs::remove_file(&part_path);
            emit_log(
                app,
                "error",
                format!(
                    "SHA-256 uyuşmazlığı! Beklenen: {}, Hesaplanan: {}",
                    exp_clean, computed
                ),
            );
            return Err(
                "İndirilen ISO dosyasının SHA-256 doğrulaması başarısız oldu; bozuk dosya silindi."
                    .to_string(),
            );
        }
        emit_log(app, "success", "İndirilen ISO SHA-256 doğrulamasından geçti.");
    }

    if dest_path.exists() {
        let _ = fs::remove_file(dest_path);
    }
    fs::rename(&part_path, dest_path)
        .map_err(|e| format!("İndirilen dosya taşınamadı: {}", e))?;

    emit_progress(
        app,
        InstallProgressEvent {
            stage: "done".to_string(),
            percent: 100.0,
            message: format!("İndirme tamamlandı: {}", filename),
            bytes_processed: downloaded,
            bytes_total: downloaded,
            speed_mb_per_sec: 0.0,
            eta_seconds: Some(0),
            current_file: Some(filename),
            dry_run: false,
        },
    );

    let mut info = inspect_iso_path(dest_path, "downloaded")?;
    if info.expected_sha256.is_none() {
        info.expected_sha256 = Some(computed);
    }
    Ok(info)
}

/// Computes streaming SHA-256 of `path`, optionally emitting `install-progress` events.
pub fn verify_iso_sha256(
    app: Option<&AppHandle>,
    path: &Path,
    expected_sha256: Option<&str>,
) -> Result<VerifyResult, String> {
    let mut file =
        File::open(path).map_err(|e| format!("ISO dosyası açılamadı ({}): {}", path.display(), e))?;
    let total_bytes = file
        .metadata()
        .map_err(|e| format!("Dosya bilgisi alınamadı: {}", e))?
        .len();

    let filename = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("AliTV.iso")
        .to_string();

    if let Some(a) = app {
        emit_log(a, "info", format!("SHA-256 hesaplanıyor: {}", filename));
    }

    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    let mut processed: u64 = 0;
    let started = Instant::now();
    let mut last_emit = Instant::now();

    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("ISO okuma hatası: {}", e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        processed += n as u64;

        if let Some(a) = app {
            if last_emit.elapsed().as_millis() >= 150 || processed == total_bytes {
                let elapsed = started.elapsed().as_secs_f64().max(0.001);
                let speed_mb = (processed as f64 / (1024.0 * 1024.0)) / elapsed;
                let percent = if total_bytes > 0 {
                    ((processed as f64 / total_bytes as f64) * 100.0).min(100.0)
                } else {
                    100.0
                };
                emit_progress(
                    a,
                    InstallProgressEvent {
                        stage: "verifying".to_string(),
                        percent,
                        message: format!("SHA-256 doğrulanıyor: {}", filename),
                        bytes_processed: processed,
                        bytes_total: total_bytes,
                        speed_mb_per_sec: (speed_mb * 10.0).round() / 10.0,
                        eta_seconds: None,
                        current_file: Some(filename.clone()),
                        dry_run: false,
                    },
                );
                last_emit = Instant::now();
            }
        }
    }

    let computed = hex::encode(hasher.finalize());
    let resolved_expected = expected_sha256
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .or_else(|| lookup_expected_sha256(path));

    let matched = resolved_expected.as_ref().map(|exp| exp == &computed);

    if let Some(a) = app {
        match matched {
            Some(true) => emit_log(
                a,
                "success",
                format!("SHA-256 doğrulandı: {}", computed),
            ),
            Some(false) => emit_log(
                a,
                "error",
                format!("SHA-256 UYUŞMADI! Hesaplanan: {}", computed),
            ),
            None => emit_log(
                a,
                "info",
                format!("SHA-256 hesaplandı (referans özet yok): {}", computed),
            ),
        }
    }

    Ok(VerifyResult {
        path: strip_verbatim_prefix(path),
        computed_sha256: computed,
        expected_sha256: resolved_expected,
        matched,
        size_bytes: total_bytes,
    })
}

/// Default destination path for downloaded ISO files (`%USERPROFILE%\Downloads\<asset_name>`).
pub fn default_download_path(asset_name: &str) -> PathBuf {
    let base = std::env::var("USERPROFILE")
        .map(|p| PathBuf::from(p).join("Downloads"))
        .unwrap_or_else(|_| std::env::temp_dir());
    base.join(asset_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_semver_ordering() {
        let v21 = parse_alitv_semver("AliTV-2.1-x86_64-UEFI.iso").unwrap();
        let v217 = parse_alitv_semver("AliTV-2.1.7-x86_64-UEFI.iso").unwrap();
        let v218 = parse_alitv_semver("AliTV-2.1.8-x86_64-UEFI.iso").unwrap();
        let v2110 = parse_alitv_semver("AliTV-2.1.10-x86_64-UEFI.iso").unwrap();
        assert_eq!(v21, (2, 1, 0));
        assert!(v21 < v217);
        assert!(v217 < v218);
        assert!(v218 < v2110);
        assert!(parse_alitv_semver("random.iso").is_none());
    }

    #[test]
    fn test_parse_sha256sums_for_file() {
        let content = "\
93cb6859944798c66a41744b7edab27bc1847d7d08f989e8c5837c66c54e2e5bb  AliTV-2.1.6-x86_64-UEFI.iso
8f1664b3079a7a09065e8ff5bde93e7af04ac16eb2dc7582f5d120212efaa3a2  AliTV-2.1.8-x86_64-UEFI.iso
";
        let hash = parse_sha256sums_for_file(content, "AliTV-2.1.8-x86_64-UEFI.iso").unwrap();
        assert_eq!(
            hash,
            "8f1664b3079a7a09065e8ff5bde93e7af04ac16eb2dc7582f5d120212efaa3a2"
        );
        assert!(parse_sha256sums_for_file(content, "missing.iso").is_none());
    }

    #[test]
    fn test_verify_iso_sha256_temp_file() {
        let tmp = std::env::temp_dir().join("alitv_test_verify_dummy.iso");
        fs::write(&tmp, b"AliTV 2.1.8 test payload").unwrap();
        let res = verify_iso_sha256(None, &tmp, None).unwrap();
        assert_eq!(res.size_bytes, 24);
        assert_eq!(res.computed_sha256.len(), 64);

        let res_match = verify_iso_sha256(None, &tmp, Some(&res.computed_sha256)).unwrap();
        assert_eq!(res_match.matched, Some(true));

        let res_mismatch = verify_iso_sha256(
            None,
            &tmp,
            Some("0000000000000000000000000000000000000000000000000000000000000000"),
        )
        .unwrap();
        assert_eq!(res_mismatch.matched, Some(false));
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn test_detect_latest_local_iso_in_workspace() {
        if let Some(info) = detect_latest_local_iso() {
            assert!(info.filename.starts_with("AliTV-"));
            assert!(info.size_bytes > 0);
        }
    }
}
