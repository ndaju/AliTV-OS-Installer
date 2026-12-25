use crate::disks::{is_elevated, query_all_disks, run_powershell, validate_disk_record, validate_target_disk, UsbDisk};
use crate::events::{emit_log, emit_progress, format_bytes, InstallProgressEvent};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::AppHandle;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WriteMode {
    UefiFat32,
    RawDd,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallRequest {
    pub iso_path: String,
    pub disk_number: u32,
    pub mode: WriteMode,
    pub confirm_token: String,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallResult {
    pub success: bool,
    pub dry_run: bool,
    pub mode: WriteMode,
    pub disk_number: u32,
    pub disk_name: String,
    pub bytes_written: u64,
    pub elapsed_seconds: f64,
    pub verified: bool,
    pub message: String,
}

/// Validates safety preconditions common to both real writes and dry-run simulations.
pub fn validate_install_preconditions(req: &InstallRequest) -> Result<u64, String> {
    if req.confirm_token.trim() != "ERASE" {
        return Err(
            "Güvenlik onayı başarısız: Devam etmek için onay kutusuna tam olarak ERASE yazmalısınız."
                .to_string(),
        );
    }

    if req.disk_number == 0 {
        return Err(
            "GÜVENLİK ENGELİ: Disk 0 (birincil sistem diski) hiçbir koşulda hedef seçilemez."
                .to_string(),
        );
    }

    let iso_path = Path::new(&req.iso_path);
    let meta = fs::metadata(iso_path)
        .map_err(|e| format!("ISO dosyası bulunamadı ({}): {}", iso_path.display(), e))?;
    if !meta.is_file() || meta.len() == 0 {
        return Err("Seçilen ISO dosyası geçersiz veya boş.".to_string());
    }

    if !req.dry_run && !is_elevated() {
        return Err(
            "Gerçek USB/HDD yazma işlemi için Yönetici (Administrator) yetkisi gereklidir. Lütfen 'Yönetici Olarak Yeniden Başlat' düğmesini kullanın."
                .to_string(),
        );
    }

    Ok(meta.len())
}

/// Executes either a safe dry-run simulation or a real UEFI FAT32 / Raw DD write.
pub async fn start_install(app: AppHandle, req: InstallRequest) -> Result<InstallResult, String> {
    let iso_size = validate_install_preconditions(&req)?;
    let started = Instant::now();

    if req.dry_run {
        return run_dry_run(&app, &req, iso_size, started).await;
    }

    // Re-validate live target disk strictly before touching any sector/partition
    let target_disk = validate_target_disk(req.disk_number)?;
    emit_log(
        &app,
        "info",
        format!(
            "Hedef disk güvenlik kontrolünden geçti: Disk {} ({}, {}, Bus={})",
            target_disk.disk_number,
            target_disk.friendly_name,
            target_disk.size_human,
            target_disk.bus_type
        ),
    );

    let iso_path = PathBuf::from(&req.iso_path);
    let mode = req.mode;

    // Run blocking I/O on Tokio's blocking thread pool so UI stays responsive
    let app_clone = app.clone();
    let disk_clone = target_disk.clone();
    let result = tokio::task::spawn_blocking(move || match mode {
        WriteMode::UefiFat32 => write_uefi_fat32(&app_clone, &iso_path, &disk_clone, started),
        WriteMode::RawDd => write_raw_dd(&app_clone, &iso_path, &disk_clone, iso_size, started),
    })
    .await
    .map_err(|e| format!("Yazma iş parçacığı hatası: {}", e))?;

    if let Err(ref err) = result {
        emit_log(&app, "error", err.clone());
        emit_progress(
            &app,
            InstallProgressEvent {
                stage: "error".to_string(),
                percent: 0.0,
                message: err.clone(),
                bytes_processed: 0,
                bytes_total: iso_size,
                speed_mb_per_sec: 0.0,
                eta_seconds: None,
                current_file: None,
                dry_run: false,
            },
        );
    }

    result
}

async fn run_dry_run(
    app: &AppHandle,
    req: &InstallRequest,
    iso_size: u64,
    started: Instant,
) -> Result<InstallResult, String> {
    // Even in dry-run, if the requested disk_number matches a real non-USB/system disk, REJECT it!
    let target_label = match query_all_disks() {
        Ok(all) => {
            if let Some(existing) = all.into_iter().find(|d| d.disk_number == req.disk_number) {
                validate_disk_record(&existing)?;
                format!("{} ({})", existing.friendly_name, existing.size_human)
            } else {
                format!("Simüle USB Disk {} (Dry-Run)", req.disk_number)
            }
        }
        Err(_) => format!("Simüle USB Disk {} (Dry-Run)", req.disk_number),
    };

    emit_log(
        app,
        "warn",
        format!(
            "[DRY-RUN] Simülasyon başlatıldı — hiçbir fiziksel diske yazılmayacak! Hedef: Disk {} ({})",
            req.disk_number, target_label
        ),
    );

    let steps: Vec<(&str, f64, &str, Option<&str>)> = match req.mode {
        WriteMode::UefiFat32 => vec![
            ("preparing", 8.0, "Dry-Run: Disk ve VDS servisi kontrol ediliyor...", None),
            ("partitioning", 18.0, "Dry-Run: GPT tablosu ve 8 GB bölüm planlanıyor...", None),
            ("formatting", 30.0, "Dry-Run: FAT32 (ALITV21) biçimlendirme simüle ediliyor...", None),
            ("mounting", 40.0, "Dry-Run: AliTV ISO bağlanıyor...", None),
            ("copying", 62.0, "Dry-Run: /EFI önyükleyici dosyaları kopyalanıyor...", Some("EFI/BOOT/BOOTX64.EFI")),
            ("copying", 82.0, "Dry-Run: /AliTV sistem görüntüsü kopyalanıyor...", Some("AliTV/system.sfs")),
            ("flushing", 92.0, "Dry-Run: Önbellek diske aktarılıyor...", None),
            ("verifying", 98.0, "Dry-Run: Kopyalanan dosyaların SHA-256 doğrulaması...", Some("AliTV/system.sfs")),
        ],
        WriteMode::RawDd => vec![
            ("preparing", 10.0, "Dry-Run: Hedef birimler kilitleniyor ve ayrılıyor...", None),
            ("writing", 35.0, "Dry-Run: Raw DD sektör yazımı (1 MiB bloklar)...", None),
            ("writing", 68.0, "Dry-Run: Raw DD sektör yazımı devam ediyor...", None),
            ("writing", 90.0, "Dry-Run: Raw DD sektör yazımı tamamlanıyor...", None),
            ("flushing", 96.0, "Dry-Run: Disk önbelleği boşaltılıyor...", None),
        ],
    };

    for (stage, pct, msg, cur_file) in steps {
        let processed = ((iso_size as f64) * (pct / 100.0)) as u64;
        emit_log(app, "info", msg);
        emit_progress(
            app,
            InstallProgressEvent {
                stage: stage.to_string(),
                percent: pct,
                message: msg.to_string(),
                bytes_processed: processed,
                bytes_total: iso_size,
                speed_mb_per_sec: 120.0,
                eta_seconds: Some(((100.0 - pct) / 25.0).ceil() as u64),
                current_file: cur_file.map(|s| s.to_string()),
                dry_run: true,
            },
        );
        tokio::time::sleep(Duration::from_millis(220)).await;
    }

    let elapsed = started.elapsed().as_secs_f64();
    let done_msg = format!(
        "Simülasyon (Dry-Run) başarıyla tamamlandı ({:.1} sn). Gerçek yazım için Dry-Run anahtarını kapatın.",
        elapsed
    );
    emit_log(app, "success", &done_msg);
    emit_progress(
        app,
        InstallProgressEvent {
            stage: "done".to_string(),
            percent: 100.0,
            message: done_msg.clone(),
            bytes_processed: iso_size,
            bytes_total: iso_size,
            speed_mb_per_sec: 0.0,
            eta_seconds: Some(0),
            current_file: None,
            dry_run: true,
        },
    );

    Ok(InstallResult {
        success: true,
        dry_run: true,
        mode: req.mode,
        disk_number: req.disk_number,
        disk_name: target_label,
        bytes_written: iso_size,
        elapsed_seconds: elapsed,
        verified: true,
        message: done_msg,
    })
}

/// Validates that the target disk is large enough to hold the raw ISO image.
pub fn validate_raw_dd_capacity(iso_size: u64, disk_size: u64) -> Result<(), String> {
    if iso_size > disk_size {
        return Err(format!(
            "Hedef disk Raw DD yazımı için çok küçük (ISO: {}, Disk: {}).",
            format_bytes(iso_size),
            format_bytes(disk_size)
        ));
    }
    Ok(())
}

/// Builds the hardened PowerShell script that prepares a validated USB disk for UEFI FAT32.
/// Handles uninitialized (`RAW`) disks without calling `Clear-Disk` (fixes StorageWMI 41000),
/// polls StorageWMI until `PartitionStyle` transitions to `RAW` and then `GPT` before calling
/// `New-Partition`, falls back to full native `diskpart.exe /s` (clean + convert gpt + create
/// partition + format fat32 + assign) on stubborn/corrupted USB enclosures, and polls until the
/// FAT32 partition is mounted with a verified drive letter.
pub fn build_uefi_prep_script(disk_number: u32, use_8gb: bool) -> String {
    let (partition_cmd, diskpart_create) = if use_8gb {
        (
            format!(
                "$part = New-Partition -DiskNumber {} -Size 8GB -AssignDriveLetter",
                disk_number
            ),
            "create partition primary size=8192",
        )
    } else {
        (
            format!(
                "$part = New-Partition -DiskNumber {} -UseMaximumSize -AssignDriveLetter",
                disk_number
            ),
            "create partition primary",
        )
    };

    format!(
        r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$svc = Get-Service -Name vds -ErrorAction SilentlyContinue
if ($svc -and $svc.Status -ne 'Running') {{
    Start-Service -Name vds -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 1
}}
$d = Get-Disk -Number {num}
if ($d.IsOffline) {{
    Set-Disk -Number {num} -IsOffline $false -ErrorAction SilentlyContinue
}}
if ($d.IsReadOnly) {{
    Set-Disk -Number {num} -IsReadOnly $false -ErrorAction SilentlyContinue
}}
try {{
    if ($d.PartitionStyle -ne 'RAW') {{
        Clear-Disk -Number {num} -RemoveData -RemoveOEM -Confirm:$false
        for ($i = 0; $i -lt 8; $i++) {{
            Start-Sleep -Seconds 1
            Update-HostStorageCache -ErrorAction SilentlyContinue
            $d = Get-Disk -Number {num}
            if ($d.PartitionStyle -eq 'RAW') {{ break }}
        }}
    }}
    $d = Get-Disk -Number {num}
    if ($d.PartitionStyle -eq 'RAW') {{
        Initialize-Disk -Number {num} -PartitionStyle GPT
    }}
    $gptReady = $false
    for ($i = 0; $i -lt 10; $i++) {{
        $d = Get-Disk -Number {num}
        if ($d.PartitionStyle -eq 'GPT') {{
            $gptReady = $true
            break
        }}
        Start-Sleep -Seconds 1
        Update-HostStorageCache -ErrorAction SilentlyContinue
    }}
    if (-not $gptReady) {{
        throw "Disk {num} GPT durumuna geçemedi (PartitionStyle=$($d.PartitionStyle))."
    }}
    {part_cmd}
    Start-Sleep -Seconds 2
    Format-Volume -Partition $part -FileSystem FAT32 -NewFileSystemLabel 'ALITV21' -Confirm:$false | Out-Null
}} catch {{
    $psErr = $_.Exception.Message
    $dpFile = Join-Path $env:TEMP "alitv_dp_{num}_$PID.txt"
    $dpLines = @(
        "select disk {num}",
        "online disk noerr",
        "attributes disk clear readonly noerr",
        "clean",
        "convert gpt",
        "{dp_create}",
        "format fs=fat32 quick label=ALITV21",
        "assign"
    )
    try {{
        [System.IO.File]::WriteAllLines($dpFile, $dpLines, [System.Text.Encoding]::ASCII)
        $dpOut = & diskpart.exe /s $dpFile 2>&1
        $dpCode = $LASTEXITCODE
    }} finally {{
        Remove-Item -LiteralPath $dpFile -Force -ErrorAction SilentlyContinue
    }}
    if ($dpCode -ne 0) {{
        $dpText = ($dpOut | Out-String).Trim()
        throw "Disk hazırlama (StorageWMI / diskpart) başarısız: $psErr | $dpText"
    }}
    Start-Sleep -Seconds 2
    Update-HostStorageCache -ErrorAction SilentlyContinue
}}
$dl = $null
for ($i = 0; $i -lt 25; $i++) {{
    Start-Sleep -Seconds 1
    $parts = @(Get-Partition -DiskNumber {num} -ErrorAction SilentlyContinue | Where-Object {{ $_.Type -ne 'Reserved' -and $_.Size -ge 1GB }})
    $targetPart = $null
    foreach ($candPart in $parts) {{
        if ($candPart.DriveLetter -and [int]$candPart.DriveLetter -ne 0) {{
            $c = [string]$candPart.DriveLetter
            $v = Get-Volume -DriveLetter $c -ErrorAction SilentlyContinue
            if ($v -and $v.FileSystem -eq 'FAT32' -and $v.FileSystemLabel -eq 'ALITV21') {{
                $targetPart = $candPart
                break
            }}
        }}
    }}
    if (-not $targetPart) {{
        foreach ($candPart in $parts) {{
            if ($candPart.DriveLetter -and [int]$candPart.DriveLetter -ne 0) {{
                $c = [string]$candPart.DriveLetter
                $v = Get-Volume -DriveLetter $c -ErrorAction SilentlyContinue
                if ($v -and $v.FileSystem -eq 'FAT32') {{
                    $targetPart = $candPart
                    break
                }}
            }}
        }}
    }}
    if ($targetPart) {{
        $cand = [string]$targetPart.DriveLetter
        if ($cand -match '^[A-Za-z]$') {{
            $vol = Get-Volume -DriveLetter $cand -ErrorAction SilentlyContinue
            if ($vol -and $vol.FileSystem -eq 'FAT32' -and (Test-Path "$($cand):\")) {{
                $dl = $cand
                break
            }}
        }}
    }} elseif ($parts.Count -gt 0) {{
        $first = $parts[0]
        if (-not $first.DriveLetter -or [int]$first.DriveLetter -eq 0) {{
            Add-PartitionAccessPath -DiskNumber {num} -PartitionNumber $first.PartitionNumber -AssignDriveLetter -ErrorAction SilentlyContinue | Out-Null
        }}
    }}
}}
if (-not $dl) {{ throw 'FAT32 bölümü (ALITV21) hazırlandı ancak sürücü harfi doğrulanamadı.' }}
Write-Output $dl
"#,
        num = disk_number,
        part_cmd = partition_cmd,
        dp_create = diskpart_create
    )
}

/// UEFI FAT32 Mode (Recommended for both USB flash drives and external USB HDDs/SSDs):
/// 1. Starts VDS if needed
/// 2. Safely cleans non-RAW target USB disk (with diskpart fallback), initializes GPT, creates 8 GB (or max if <= 9 GB) FAT32 partition labeled `ALITV21`
/// 3. Mounts ISO (dismounting stale mount first & polling drive letter), copies `/AliTV` and `/EFI` with live progress & source SHA-256 capture
/// 4. Flushes volume cache (`Write-VolumeCache`)
/// 5. Verifies SHA-256 of every copied payload file on target!
fn write_uefi_fat32(
    app: &AppHandle,
    iso_path: &Path,
    disk: &UsbDisk,
    started: Instant,
) -> Result<InstallResult, String> {
    let iso_escaped = iso_path.to_string_lossy().replace('\'', "''");

    emit_progress(
        app,
        InstallProgressEvent {
            stage: "preparing".to_string(),
            percent: 3.0,
            message: "Virtual Disk Service (vds) kontrol ediliyor...".to_string(),
            bytes_processed: 0,
            bytes_total: 0,
            speed_mb_per_sec: 0.0,
            eta_seconds: None,
            current_file: None,
            dry_run: false,
        },
    );
    emit_log(app, "info", "VDS servisi başlatılıyor ve disk hazırlanıyor...");

    let use_8gb = disk.size_bytes > (9 * 1024 * 1024 * 1024);

    emit_progress(
        app,
        InstallProgressEvent {
            stage: "partitioning".to_string(),
            percent: 10.0,
            message: format!(
                "Disk {} temizleniyor ve GPT + FAT32 (ALITV21) bölümü oluşturuluyor...",
                disk.disk_number
            ),
            bytes_processed: 0,
            bytes_total: 0,
            speed_mb_per_sec: 0.0,
            eta_seconds: None,
            current_file: None,
            dry_run: false,
        },
    );

    let prep_script = build_uefi_prep_script(disk.disk_number, use_8gb);

    let target_letter = run_powershell(&prep_script)?
        .trim()
        .trim_end_matches(':')
        .to_string();
    if target_letter.is_empty() {
        return Err("Hedef FAT32 bölümünün sürücü harfi alınamadı.".to_string());
    }
    emit_log(
        app,
        "success",
        format!(
            "Disk {} GPT + FAT32 (ALITV21) olarak biçimlendirildi ({}:).",
            disk.disk_number, target_letter
        ),
    );

    emit_progress(
        app,
        InstallProgressEvent {
            stage: "mounting".to_string(),
            percent: 18.0,
            message: "AliTV ISO görüntüsü bağlanıyor...".to_string(),
            bytes_processed: 0,
            bytes_total: 0,
            speed_mb_per_sec: 0.0,
            eta_seconds: None,
            current_file: None,
            dry_run: false,
        },
    );

    let mount_script = format!(
        r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Dismount-DiskImage -ImagePath '{iso}' -ErrorAction SilentlyContinue | Out-Null
Start-Sleep -Milliseconds 300
$img = Mount-DiskImage -ImagePath '{iso}' -PassThru
$dl = $null
for ($i = 0; $i -lt 30; $i++) {{
    Start-Sleep -Milliseconds 500
    $vol = $img | Get-Volume -ErrorAction SilentlyContinue | Where-Object {{ $_.DriveLetter }} | Select-Object -First 1
    if ($vol -and $vol.DriveLetter) {{
        $cand = [string]$vol.DriveLetter
        if (Test-Path "$($cand):\") {{
            $dl = $cand
            break
        }}
    }}
}}
if (-not $dl) {{ throw 'ISO bağlandı ancak sürücü harfi alınamadı.' }}
Write-Output $dl
"#,
        iso = iso_escaped
    );

    let iso_letter = run_powershell(&mount_script)?
        .trim()
        .trim_end_matches(':')
        .to_string();
    if iso_letter.is_empty() {
        let _ = dismount_iso(&iso_escaped);
        return Err("ISO sürücü harfi alınamadı.".to_string());
    }
    emit_log(
        app,
        "info",
        format!("ISO bağlandı: {}:\\", iso_letter),
    );

    let copy_and_verify = (|| -> Result<(u64, usize), String> {
        let src_root = PathBuf::from(format!("{}:\\", iso_letter));
        let dst_root = PathBuf::from(format!("{}:\\", target_letter));

        let mut files_to_copy: Vec<(PathBuf, PathBuf, String, u64)> = Vec::new();
        for folder in ["EFI", "AliTV"] {
            let src_dir = src_root.join(folder);
            if src_dir.is_dir() {
                collect_files_recursive(&src_dir, &src_root, &dst_root, &mut files_to_copy)?;
            }
        }
        if files_to_copy.is_empty() {
            return Err(
                "ISO içinde /EFI veya /AliTV klasörleri bulunamadı. Geçerli bir AliTV UEFI ISO seçin."
                    .to_string(),
            );
        }

        let total_bytes: u64 = files_to_copy.iter().map(|(_, _, _, sz)| *sz).sum();
        emit_log(
            app,
            "info",
            format!(
                "{} dosya kopyalanacak (toplam {}).",
                files_to_copy.len(),
                format_bytes(total_bytes)
            ),
        );

        let mut copied_bytes: u64 = 0;
        let mut expected_hashes: HashMap<PathBuf, (String, String)> = HashMap::new();
        let copy_started = Instant::now();
        let mut last_emit = Instant::now();
        let mut buf = vec![0u8; 1024 * 1024];

        for (src_file, dst_file, rel_name, _) in &files_to_copy {
            if let Some(parent) = dst_file.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Hedef klasör oluşturulamadı ({}): {}", parent.display(), e))?;
            }
            let mut reader = File::open(src_file)
                .map_err(|e| format!("Kaynak dosya açılamadı ({}): {}", rel_name, e))?;
            let mut writer = match File::create(dst_file) {
                Ok(f) => f,
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(500));
                    File::create(dst_file)
                        .map_err(|e| format!("Hedef dosya oluşturulamadı ({}): {}", rel_name, e))?
                }
            };
            let mut hasher = Sha256::new();

            loop {
                let n = reader
                    .read(&mut buf)
                    .map_err(|e| format!("Okuma hatası ({}): {}", rel_name, e))?;
                if n == 0 {
                    break;
                }
                writer
                    .write_all(&buf[..n])
                    .map_err(|e| format!("Yazma hatası ({}): {}", rel_name, e))?;
                hasher.update(&buf[..n]);
                copied_bytes += n as u64;

                if last_emit.elapsed().as_millis() >= 150 || copied_bytes == total_bytes {
                    let elapsed = copy_started.elapsed().as_secs_f64().max(0.001);
                    let speed_mb = (copied_bytes as f64 / (1024.0 * 1024.0)) / elapsed;
                    let ratio = if total_bytes > 0 {
                        copied_bytes as f64 / total_bytes as f64
                    } else {
                        1.0
                    };
                    let pct = 20.0 + ratio * 65.0; // 20% .. 85%
                    let eta = if total_bytes > copied_bytes && speed_mb > 0.05 {
                        let rem_mb = (total_bytes - copied_bytes) as f64 / (1024.0 * 1024.0);
                        Some((rem_mb / speed_mb).ceil() as u64)
                    } else {
                        None
                    };
                    emit_progress(
                        app,
                        InstallProgressEvent {
                            stage: "copying".to_string(),
                            percent: pct.min(85.0),
                            message: format!("Kopyalanıyor: {}", rel_name),
                            bytes_processed: copied_bytes,
                            bytes_total: total_bytes,
                            speed_mb_per_sec: (speed_mb * 10.0).round() / 10.0,
                            eta_seconds: eta,
                            current_file: Some(rel_name.clone()),
                            dry_run: false,
                        },
                    );
                    last_emit = Instant::now();
                }
            }
            writer
                .sync_all()
                .map_err(|e| format!("Dosya senkronizasyon hatası ({}): {}", rel_name, e))?;
            expected_hashes.insert(
                dst_file.clone(),
                (rel_name.clone(), hex::encode(hasher.finalize())),
            );
        }

        // Flush Windows volume cache
        emit_progress(
            app,
            InstallProgressEvent {
                stage: "flushing".to_string(),
                percent: 87.0,
                message: format!("{}: birim önbelleği diske aktarılıyor...", target_letter),
                bytes_processed: total_bytes,
                bytes_total: total_bytes,
                speed_mb_per_sec: 0.0,
                eta_seconds: None,
                current_file: None,
                dry_run: false,
            },
        );
        let flush_script = format!("Write-VolumeCache -DriveLetter '{}'", target_letter);
        let _ = run_powershell(&flush_script);

        // Verify SHA-256 of every copied payload file
        emit_log(app, "info", "Kopyalanan dosyaların SHA-256 doğrulaması başlıyor...");
        let mut verified_bytes: u64 = 0;
        let verify_started = Instant::now();
        for (dst_file, (rel_name, expected_hash)) in &expected_hashes {
            let mut f = File::open(dst_file)
                .map_err(|e| format!("Doğrulama için dosya açılamadı ({}): {}", rel_name, e))?;
            let mut hasher = Sha256::new();
            loop {
                let n = f
                    .read(&mut buf)
                    .map_err(|e| format!("Doğrulama okuma hatası ({}): {}", rel_name, e))?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                verified_bytes += n as u64;

                if last_emit.elapsed().as_millis() >= 180 || verified_bytes == total_bytes {
                    let elapsed = verify_started.elapsed().as_secs_f64().max(0.001);
                    let speed_mb = (verified_bytes as f64 / (1024.0 * 1024.0)) / elapsed;
                    let ratio = if total_bytes > 0 {
                        verified_bytes as f64 / total_bytes as f64
                    } else {
                        1.0
                    };
                    emit_progress(
                        app,
                        InstallProgressEvent {
                            stage: "verifying".to_string(),
                            percent: (88.0 + ratio * 11.0).min(99.0),
                            message: format!("SHA-256 doğrulanıyor: {}", rel_name),
                            bytes_processed: verified_bytes,
                            bytes_total: total_bytes,
                            speed_mb_per_sec: (speed_mb * 10.0).round() / 10.0,
                            eta_seconds: None,
                            current_file: Some(rel_name.clone()),
                            dry_run: false,
                        },
                    );
                    last_emit = Instant::now();
                }
            }
            let actual = hex::encode(hasher.finalize());
            if &actual != expected_hash {
                return Err(format!(
                    "USB üzerindeki {} dosyasının SHA-256 doğrulaması başarısız! (Beklenen: {}, Okunan: {})",
                    rel_name, expected_hash, actual
                ));
            }
        }

        Ok((total_bytes, files_to_copy.len()))
    })();

    // Always dismount ISO even if copy/verify failed
    let _ = dismount_iso(&iso_escaped);

    let (bytes_written, file_count) = copy_and_verify?;
    let elapsed = started.elapsed().as_secs_f64();
    let msg = format!(
        "AliTV UEFI FAT32 kurulum medyası hazır! {} dosya ({}) kopyalandı ve SHA-256 ile doğrulandı ({:.1} sn).",
        file_count,
        format_bytes(bytes_written),
        elapsed
    );

    emit_log(app, "success", &msg);
    emit_progress(
        app,
        InstallProgressEvent {
            stage: "done".to_string(),
            percent: 100.0,
            message: msg.clone(),
            bytes_processed: bytes_written,
            bytes_total: bytes_written,
            speed_mb_per_sec: 0.0,
            eta_seconds: Some(0),
            current_file: None,
            dry_run: false,
        },
    );

    Ok(InstallResult {
        success: true,
        dry_run: false,
        mode: WriteMode::UefiFat32,
        disk_number: disk.disk_number,
        disk_name: format!("{} ({})", disk.friendly_name, disk.size_human),
        bytes_written,
        elapsed_seconds: elapsed,
        verified: true,
        message: msg,
    })
}

fn dismount_iso(iso_escaped: &str) -> Result<String, String> {
    let script = format!(
        "Dismount-DiskImage -ImagePath '{}' -ErrorAction SilentlyContinue",
        iso_escaped
    );
    run_powershell(&script)
}

fn collect_files_recursive(
    dir: &Path,
    src_root: &Path,
    dst_root: &Path,
    out: &mut Vec<(PathBuf, PathBuf, String, u64)>,
) -> Result<(), String> {
    let entries =
        fs::read_dir(dir).map_err(|e| format!("Klasör okunamadı ({}): {}", dir.display(), e))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files_recursive(&path, src_root, dst_root, out)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(src_root)
                .map_err(|e| format!("Göreli yol hatası: {}", e))?;
            let dst = dst_root.join(rel);
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            let sz = entry.metadata().map(|m| m.len()).unwrap_or(0);
            out.push((path, dst, rel_str, sz));
        }
    }
    Ok(())
}

/// Raw DD Mode:
/// Locks & dismounts all volumes on the target USB disk, streams ISO in 1 MiB sector-aligned chunks
/// directly to `\\.\PhysicalDrive{N}`, flushes buffers, and verifies written size.
#[cfg(windows)]
fn write_raw_dd(
    app: &AppHandle,
    iso_path: &Path,
    disk: &UsbDisk,
    iso_size: u64,
    started: Instant,
) -> Result<InstallResult, String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FlushFileBuffers, SetFilePointerEx, WriteFile, FILE_ATTRIBUTE_NORMAL,
        FILE_BEGIN, FILE_FLAG_WRITE_THROUGH, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Ioctl::{FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME};
    use windows_sys::Win32::System::IO::DeviceIoControl;

    validate_raw_dd_capacity(iso_size, disk.size_bytes)?;

    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;

    struct OwnedHandle(HANDLE);
    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    emit_progress(
        app,
        InstallProgressEvent {
            stage: "preparing".to_string(),
            percent: 2.0,
            message: format!("Disk {} üzerindeki birimler kilitleniyor ve ayrılıyor...", disk.disk_number),
            bytes_processed: 0,
            bytes_total: iso_size,
            speed_mb_per_sec: 0.0,
            eta_seconds: None,
            current_file: None,
            dry_run: false,
        },
    );

    // Prepare disk & clear existing partition table BEFORE opening volume locks
    let prep_dd_script = format!(
        r#"
$ErrorActionPreference = 'SilentlyContinue'
$svc = Get-Service -Name vds -ErrorAction SilentlyContinue
if ($svc -and $svc.Status -ne 'Running') {{
    Start-Service -Name vds -ErrorAction SilentlyContinue
    Start-Sleep -Seconds 1
}}
$d = Get-Disk -Number {num}
if ($d) {{
    if ($d.IsOffline) {{ Set-Disk -Number {num} -IsOffline $false -ErrorAction SilentlyContinue }}
    if ($d.IsReadOnly) {{ Set-Disk -Number {num} -IsReadOnly $false -ErrorAction SilentlyContinue }}
    if ($d.PartitionStyle -ne 'RAW') {{
        Clear-Disk -Number {num} -RemoveData -RemoveOEM -Confirm:$false -ErrorAction SilentlyContinue
        Start-Sleep -Seconds 1
    }}
}}
"#,
        num = disk.disk_number
    );
    let _ = run_powershell(&prep_dd_script);

    // Lock & dismount every volume on the target disk
    let mut locked_volumes: Vec<OwnedHandle> = Vec::new();
    for letter in &disk.drive_letters {
        let clean = letter.trim().trim_end_matches('\\').trim_end_matches(':');
        if clean.is_empty() || clean.eq_ignore_ascii_case("C") {
            continue;
        }
        let vol_path = format!(r"\\.\{}:", clean);
        let wide: Vec<u16> = OsStr::new(&vol_path).encode_wide().chain(Some(0)).collect();
        let h = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if h != INVALID_HANDLE_VALUE && !h.is_null() {
            let mut returned: u32 = 0;
            unsafe {
                DeviceIoControl(
                    h,
                    FSCTL_LOCK_VOLUME,
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    0,
                    &mut returned,
                    std::ptr::null_mut(),
                );
                DeviceIoControl(
                    h,
                    FSCTL_DISMOUNT_VOLUME,
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    0,
                    &mut returned,
                    std::ptr::null_mut(),
                );
            }
            emit_log(app, "info", format!("Birim kilitlendi ve ayrıldı: {}:", clean));
            locked_volumes.push(OwnedHandle(h));
        }
    }

    let drive_path = format!(r"\\.\PhysicalDrive{}", disk.disk_number);
    emit_log(app, "info", format!("Ham disk aygıtı açılıyor: {}", drive_path));
    let wide_drive: Vec<u16> = OsStr::new(&drive_path).encode_wide().chain(Some(0)).collect();
    let drive_handle = unsafe {
        CreateFileW(
            wide_drive.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_WRITE_THROUGH,
            std::ptr::null_mut(),
        )
    };
    if drive_handle == INVALID_HANDLE_VALUE || drive_handle.is_null() {
        return Err(format!(
            "{} açılamadı (Windows hata kodu: {}). Yönetici yetkisi ve açık dosyaları kontrol edin.",
            drive_path,
            std::io::Error::last_os_error()
        ));
    }
    let drive = OwnedHandle(drive_handle);

    let mut iso_file =
        File::open(iso_path).map_err(|e| format!("ISO dosyası açılamadı: {}", e))?;
    let mut buf = vec![0u8; 1024 * 1024]; // 1 MiB sector-aligned chunks
    let mut total_written: u64 = 0;
    let write_started = Instant::now();
    let mut last_emit = Instant::now();

    loop {
        let mut filled = 0usize;
        while filled < buf.len() {
            let n = iso_file
                .read(&mut buf[filled..])
                .map_err(|e| format!("ISO okuma hatası: {}", e))?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        if filled == 0 {
            break;
        }

        // Pad final chunk to 512-byte sector boundary
        let write_len = if filled % 512 == 0 {
            filled
        } else {
            let padded = ((filled / 512) + 1) * 512;
            buf[filled..padded].fill(0);
            padded
        };

        let mut written_now: u32;
        let mut attempt = 0u32;
        loop {
            written_now = 0;
            let ok = unsafe {
                WriteFile(
                    drive.0,
                    buf.as_ptr(),
                    write_len as u32,
                    &mut written_now,
                    std::ptr::null_mut(),
                )
            };
            if ok != 0 && written_now == write_len as u32 {
                break;
            }
            let err = std::io::Error::last_os_error();
            let code = err.raw_os_error().unwrap_or(0);
            if (code == 5 || code == 21) && attempt < 3 {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(500));
                unsafe {
                    SetFilePointerEx(drive.0, total_written as i64, std::ptr::null_mut(), FILE_BEGIN);
                }
                continue;
            }
            return Err(format!(
                "Raw DD yazma hatası ({} konumunda): {}",
                format_bytes(total_written),
                err
            ));
        }

        total_written += filled as u64;
        if last_emit.elapsed().as_millis() >= 150 || total_written >= iso_size {
            let elapsed = write_started.elapsed().as_secs_f64().max(0.001);
            let speed_mb = (total_written as f64 / (1024.0 * 1024.0)) / elapsed;
            let pct = if iso_size > 0 {
                ((total_written as f64 / iso_size as f64) * 95.0).min(95.0)
            } else {
                95.0
            };
            let eta = if iso_size > total_written && speed_mb > 0.05 {
                let rem_mb = (iso_size - total_written) as f64 / (1024.0 * 1024.0);
                Some((rem_mb / speed_mb).ceil() as u64)
            } else {
                None
            };
            emit_progress(
                app,
                InstallProgressEvent {
                    stage: "writing".to_string(),
                    percent: pct,
                    message: format!(
                        "Raw DD yazılıyor: {} / {}",
                        format_bytes(total_written),
                        format_bytes(iso_size)
                    ),
                    bytes_processed: total_written,
                    bytes_total: iso_size,
                    speed_mb_per_sec: (speed_mb * 10.0).round() / 10.0,
                    eta_seconds: eta,
                    current_file: None,
                    dry_run: false,
                },
            );
            last_emit = Instant::now();
        }
    }

    emit_progress(
        app,
        InstallProgressEvent {
            stage: "flushing".to_string(),
            percent: 97.0,
            message: "Disk tamponu boşaltılıyor ve boyut doğrulanıyor...".to_string(),
            bytes_processed: total_written,
            bytes_total: iso_size,
            speed_mb_per_sec: 0.0,
            eta_seconds: None,
            current_file: None,
            dry_run: false,
        },
    );

    unsafe {
        FlushFileBuffers(drive.0);
    }
    drop(drive);
    drop(locked_volumes);

    if total_written < iso_size {
        return Err(format!(
            "Yazılan boyut eksik: {} / {}",
            format_bytes(total_written),
            format_bytes(iso_size)
        ));
    }

    let elapsed = started.elapsed().as_secs_f64();
    let msg = format!(
        "Raw DD yazımı tamamlandı! {} doğrudan Disk {} üzerine yazıldı ({:.1} sn).",
        format_bytes(total_written),
        disk.disk_number,
        elapsed
    );
    emit_log(app, "success", &msg);
    emit_progress(
        app,
        InstallProgressEvent {
            stage: "done".to_string(),
            percent: 100.0,
            message: msg.clone(),
            bytes_processed: total_written,
            bytes_total: iso_size,
            speed_mb_per_sec: 0.0,
            eta_seconds: Some(0),
            current_file: None,
            dry_run: false,
        },
    );

    Ok(InstallResult {
        success: true,
        dry_run: false,
        mode: WriteMode::RawDd,
        disk_number: disk.disk_number,
        disk_name: format!("{} ({})", disk.friendly_name, disk.size_human),
        bytes_written: total_written,
        elapsed_seconds: elapsed,
        verified: true,
        message: msg,
    })
}

#[cfg(not(windows))]
fn write_raw_dd(
    _app: &AppHandle,
    _iso_path: &Path,
    _disk: &UsbDisk,
    _iso_size: u64,
    _started: Instant,
) -> Result<InstallResult, String> {
    Err("Raw DD yazımı yalnızca Windows üzerinde desteklenir.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_confirm_token_required() {
        let req = InstallRequest {
            iso_path: "dummy.iso".to_string(),
            disk_number: 2,
            mode: WriteMode::UefiFat32,
            confirm_token: "erase".to_string(), // lowercase must fail
            dry_run: true,
        };
        let err = validate_install_preconditions(&req).unwrap_err();
        assert!(err.contains("ERASE"));
    }

    #[test]
    fn test_dry_run_still_rejects_disk_zero() {
        let req = InstallRequest {
            iso_path: "dummy.iso".to_string(),
            disk_number: 0,
            mode: WriteMode::RawDd,
            confirm_token: "ERASE".to_string(),
            dry_run: true,
        };
        let err = validate_install_preconditions(&req).unwrap_err();
        assert!(err.contains("Disk 0"));
    }

    #[test]
    fn test_write_mode_serialization() {
        assert_eq!(
            serde_json::to_string(&WriteMode::UefiFat32).unwrap(),
            "\"uefi_fat32\""
        );
        assert_eq!(
            serde_json::to_string(&WriteMode::RawDd).unwrap(),
            "\"raw_dd\""
        );
    }

    #[test]
    fn test_prep_script_handles_raw_disk_and_diskpart_fallback() {
        let s8 = build_uefi_prep_script(1, true);
        assert!(s8.contains("PartitionStyle -ne 'RAW'"));
        assert!(s8.contains("PartitionStyle -eq 'GPT'"));
        assert!(s8.contains("diskpart.exe /s $dpFile"));
        assert!(s8.contains("create partition primary size=8192"));
        assert!(s8.contains("format fs=fat32 quick label=ALITV21"));
        assert!(s8.contains("assign"));
        assert!(s8.contains("Remove-Item -LiteralPath $dpFile"));
        assert!(s8.contains("Test-Path"));
        assert!(s8.contains("ALITV21"));
        assert!(s8.contains("-Size 8GB"));

        let s_max = build_uefi_prep_script(2, false);
        assert!(s_max.contains("-UseMaximumSize"));
        assert!(s_max.contains("select disk 2"));
        assert!(s_max.contains("\"create partition primary\""));
    }

    #[test]
    fn test_raw_dd_size_validation() {
        assert!(validate_raw_dd_capacity(2_000, 4_000).is_ok());
        assert!(validate_raw_dd_capacity(4_000, 4_000).is_ok());
        let err = validate_raw_dd_capacity(5_000, 4_000).unwrap_err();
        assert!(err.contains("küçük"));
    }
}
