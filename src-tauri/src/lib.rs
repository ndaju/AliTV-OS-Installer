pub mod disks;
pub mod events;
pub mod iso;
pub mod writer;

use serde::Serialize;
use std::path::PathBuf;
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemStatus {
    pub is_elevated: bool,
    pub app_version: String,
    pub default_repo: String,
    pub os: String,
}

#[tauri::command]
fn get_system_status() -> SystemStatus {
    SystemStatus {
        is_elevated: disks::is_elevated(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        default_repo: iso::DEFAULT_GITHUB_REPO.to_string(),
        os: std::env::consts::OS.to_string(),
    }
}

#[tauri::command]
fn detect_local_iso() -> Option<iso::IsoInfo> {
    iso::detect_latest_local_iso()
}

#[tauri::command]
async fn pick_iso_file(app: AppHandle) -> Result<Option<iso::IsoInfo>, String> {
    let picked = tokio::task::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title("AliTV ISO Dosyası Seç")
            .add_filter("ISO Disk Görüntüsü", &["iso"])
            .blocking_pick_file()
    })
    .await
    .map_err(|e| format!("Dosya seçici hatası: {}", e))?;

    match picked {
        Some(file_path) => {
            let path = file_path
                .into_path()
                .map_err(|e| format!("Geçersiz dosya yolu: {}", e))?;
            let info = iso::inspect_iso_path(&path, "picked")?;
            Ok(Some(info))
        }
        None => Ok(None),
    }
}

#[tauri::command]
async fn fetch_latest_release(repo: Option<String>) -> Result<iso::ReleaseIsoInfo, String> {
    iso::fetch_latest_release_info(repo).await
}

#[tauri::command]
async fn download_latest_iso(
    app: AppHandle,
    url: String,
    dest_path: Option<String>,
    expected_sha256: Option<String>,
) -> Result<iso::IsoInfo, String> {
    let target_path = match dest_path.filter(|s| !s.trim().is_empty()) {
        Some(p) => PathBuf::from(p),
        None => {
            let asset_name = url
                .rsplit('/')
                .next()
                .filter(|s| s.to_ascii_lowercase().ends_with(".iso"))
                .unwrap_or("AliTV-latest-x86_64-UEFI.iso");
            iso::default_download_path(asset_name)
        }
    };

    iso::download_iso(&app, &url, &target_path, expected_sha256.as_deref()).await
}

#[tauri::command]
async fn verify_iso(
    app: AppHandle,
    path: String,
    expected_sha256: Option<String>,
) -> Result<iso::VerifyResult, String> {
    let p = PathBuf::from(path);
    tokio::task::spawn_blocking(move || {
        iso::verify_iso_sha256(Some(&app), &p, expected_sha256.as_deref())
    })
    .await
    .map_err(|e| format!("Doğrulama iş parçacığı hatası: {}", e))?
}

#[tauri::command]
async fn list_usb_disks() -> Result<Vec<disks::UsbDisk>, String> {
    tokio::task::spawn_blocking(disks::list_usb_disks)
        .await
        .map_err(|e| format!("Disk tarama iş parçacığı hatası: {}", e))?
}

#[tauri::command]
async fn start_install(
    app: AppHandle,
    iso_path: String,
    disk_number: u32,
    mode: writer::WriteMode,
    confirm_token: String,
    dry_run: bool,
) -> Result<writer::InstallResult, String> {
    let req = writer::InstallRequest {
        iso_path,
        disk_number,
        mode,
        confirm_token,
        dry_run,
    };
    writer::start_install(app, req).await
}

#[tauri::command]
fn relaunch_as_admin(app: AppHandle) -> Result<(), String> {
    disks::relaunch_as_admin()?;
    app.exit(0);
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            get_system_status,
            detect_local_iso,
            pick_iso_file,
            fetch_latest_release,
            download_latest_iso,
            verify_iso,
            list_usb_disks,
            start_install,
            relaunch_as_admin,
        ])
        .run(tauri::generate_context!())
        .expect("AliTV OS Installer Tauri uygulaması başlatılamadı");
}
