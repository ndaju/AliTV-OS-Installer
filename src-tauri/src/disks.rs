use crate::events::format_bytes;
use serde::{Deserialize, Serialize};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Minimum allowed USB disk size (4 GiB) to hold AliTV 2.1 UEFI payload.
pub const MIN_USB_SIZE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UsbDisk {
    pub disk_number: u32,
    pub friendly_name: String,
    pub serial_number: String,
    pub size_bytes: u64,
    pub size_human: String,
    pub bus_type: String,
    pub media_type: String,
    pub is_removable: bool,
    /// `"usb_flash"` or `"external_usb_disk"`
    pub device_kind: String,
    pub partition_style: String,
    pub drive_letters: Vec<String>,
    pub is_system: bool,
    pub is_boot: bool,
    pub is_offline: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawPsDisk {
    number: u32,
    friendly_name: Option<String>,
    serial_number: Option<String>,
    size: Option<u64>,
    bus_type: Option<String>,
    media_type: Option<String>,
    is_removable: Option<bool>,
    partition_style: Option<String>,
    drive_letters: Option<Vec<String>>,
    is_system: Option<bool>,
    is_boot: Option<bool>,
    is_offline: Option<bool>,
}

/// Encodes a PowerShell script as UTF-16LE Base64 for `-EncodedCommand`.
pub fn encode_powershell_utf16le(script: &str) -> String {
    let utf16_bytes: Vec<u8> = script
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    base64_encode(&utf16_bytes)
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(((input.len() + 2) / 3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Strips PowerShell CLIXML framing and decodes `_x000D__x000A_` / basic XML entities into clean text.
pub fn clean_powershell_error(raw: &str) -> String {
    let trimmed = raw.trim();
    if !trimmed.contains("#< CLIXML") && !trimmed.contains("<Objs") {
        return trimmed.to_string();
    }

    let without_header = trimmed.replace("#< CLIXML", "");
    let mut parts: Vec<String> = Vec::new();
    let mut rest = without_header.as_str();

    while let Some(open_idx) = rest.find("<S ") {
        let after_open = &rest[open_idx + 3..];
        let Some(gt_idx) = after_open.find('>') else {
            break;
        };
        let is_error = after_open[..gt_idx].contains("S=\"Error\"");
        let content_start = &after_open[gt_idx + 1..];
        let Some(close_idx) = content_start.find("</S>") else {
            break;
        };
        if is_error {
            let chunk = &content_start[..close_idx];
            parts.push(chunk.to_string());
        }
        rest = &content_start[close_idx + 4..];
    }

    let joined = if !parts.is_empty() {
        parts.join("")
    } else {
        // Fallback: strip any XML tags if no <S S="Error"> elements matched
        let mut stripped = String::with_capacity(without_header.len());
        let mut in_tag = false;
        for ch in without_header.chars() {
            match ch {
                '<' => in_tag = true,
                '>' => in_tag = false,
                _ if !in_tag => stripped.push(ch),
                _ => {}
            }
        }
        stripped
    };

    let decoded = joined
        .replace("_x000D__x000A_", "\n")
        .replace("_x000A_", "\n")
        .replace("_x000D_", "\n")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&");

    let mut clean_lines: Vec<&str> = Vec::new();
    let mut prev_blank = false;
    for line in decoded.lines() {
        let l = line.trim_end();
        if l.trim().is_empty() {
            if !prev_blank && !clean_lines.is_empty() {
                clean_lines.push("");
                prev_blank = true;
            }
        } else {
            clean_lines.push(l);
            prev_blank = false;
        }
    }
    clean_lines.join("\n").trim().to_string()
}

/// Runs a PowerShell command cleanly with hidden window and UTF-8 output on Windows.
pub fn run_powershell(script: &str) -> Result<String, String> {
    let wrapped = format!(
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; $OutputEncoding = [System.Text.Encoding]::UTF8;\n{}",
        script
    );
    let encoded = encode_powershell_utf16le(&wrapped);
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-OutputFormat",
        "Text",
        "-EncodedCommand",
        &encoded,
    ]);

    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd
        .output()
        .map_err(|e| format!("PowerShell başlatılamadı: {}", e))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if !output.status.success() {
        let detail_raw = if !stderr.is_empty() { stderr } else { stdout };
        let detail = clean_powershell_error(&detail_raw);
        return Err(format!("PowerShell komutu başarısız: {}", detail));
    }

    Ok(stdout)
}

/// HARD SAFETY GUARD — Pure validation logic so it can be exhaustively unit-tested.
/// Strictly blocks Disk 0, IsSystem, IsBoot, any disk hosting `C:`, any non-USB bus,
/// and disks smaller than 4 GiB.
pub fn validate_disk_record(disk: &UsbDisk) -> Result<(), String> {
    if disk.disk_number == 0 {
        return Err(
            "GÜVENLİK ENGELİ: Disk 0 (birincil sistem diski) hiçbir koşulda hedef seçilemez."
                .to_string(),
        );
    }

    if disk.is_system {
        return Err(format!(
            "GÜVENLİK ENGELİ: Disk {} Windows sistem diski (IsSystem=true) olarak işaretli ve koruma altındadır.",
            disk.disk_number
        ));
    }

    if disk.is_boot {
        return Err(format!(
            "GÜVENLİK ENGELİ: Disk {} önyükleme diski (IsBoot=true) olarak işaretli ve koruma altındadır.",
            disk.disk_number
        ));
    }

    let hosts_c_drive = disk.drive_letters.iter().any(|letter| {
        let clean = letter.trim().trim_end_matches(':').trim_end_matches('\\');
        clean.eq_ignore_ascii_case("C")
    });
    if hosts_c_drive {
        return Err(format!(
            "GÜVENLİK ENGELİ: Disk {} üzerinde C: sistem sürücüsü bulunuyor ve koruma altındadır.",
            disk.disk_number
        ));
    }

    if !disk.bus_type.trim().eq_ignore_ascii_case("USB") {
        return Err(format!(
            "GÜVENLİK ENGELİ: Disk {} USB veri yolunda değil (BusType={}). Yalnızca USB bellekler ve harici USB diskler desteklenir.",
            disk.disk_number, disk.bus_type
        ));
    }

    if disk.size_bytes < MIN_USB_SIZE_BYTES {
        return Err(format!(
            "Hedef USB disk kapasitesi çok küçük ({}). AliTV kurulum medyası için en az 4 GB gereklidir.",
            format_bytes(disk.size_bytes)
        ));
    }

    Ok(())
}

/// Queries ALL physical disks on Windows via CIM/Storage cmdlets (read-only).
pub fn query_all_disks() -> Result<Vec<UsbDisk>, String> {
    let ps_script = r#"
$ErrorActionPreference = 'Stop'
$physMap = @{}
try {
    Get-PhysicalDisk | ForEach-Object {
        if ($null -ne $_.DeviceId) {
            $physMap["$($_.DeviceId)"] = [string]$_.MediaType
        }
    }
} catch {}

$disks = @(Get-Disk | Sort-Object Number | ForEach-Object {
    $d = $_
    $letters = @()
    try {
        $letters = @(Get-Partition -DiskNumber $d.Number -ErrorAction SilentlyContinue |
            Where-Object { $_.DriveLetter -and [int]$_.DriveLetter -ne 0 } |
            ForEach-Object { "$($_.DriveLetter):" } |
            Select-Object -Unique)
    } catch {}

    $mType = $physMap["$($d.Number)"]
    if (-not $mType) { $mType = 'Unspecified' }

    # Detect removable USB flash vs external fixed USB HDD/SSD
    $isRemovable = $false
    try {
        $wmiDisk = Get-CimInstance -ClassName Win32_DiskDrive -Filter "Index=$($d.Number)" -ErrorAction SilentlyContinue
        if ($wmiDisk -and $wmiDisk.MediaType -match 'Removable') {
            $isRemovable = $true
        }
    } catch {}

    [PSCustomObject]@{
        Number         = [uint32]$d.Number
        FriendlyName   = [string]$d.FriendlyName
        SerialNumber   = if ($d.SerialNumber) { ([string]$d.SerialNumber).Trim() } else { '' }
        Size           = [uint64]$d.Size
        BusType        = [string]$d.BusType
        MediaType      = [string]$mType
        IsRemovable    = [bool]$isRemovable
        PartitionStyle = [string]$d.PartitionStyle
        DriveLetters   = [string[]]$letters
        IsSystem       = [bool]$d.IsSystem
        IsBoot         = [bool]$d.IsBoot
        IsOffline      = [bool]$d.IsOffline
    }
})

if ($disks.Count -eq 0) {
    '[]'
} else {
    $disks | ConvertTo-Json -Depth 4 -Compress
}
"#;

    let raw_json = run_powershell(ps_script)?;
    if raw_json.is_empty() || raw_json == "null" {
        return Ok(Vec::new());
    }

    let raw_disks: Vec<RawPsDisk> = if raw_json.starts_with('[') {
        serde_json::from_str(&raw_json)
            .map_err(|e| format!("Disk listesi JSON ayrıştırma hatası: {}", e))?
    } else {
        let single: RawPsDisk = serde_json::from_str(&raw_json)
            .map_err(|e| format!("Tekli disk JSON ayrıştırma hatası: {}", e))?;
        vec![single]
    };

    let result = raw_disks
        .into_iter()
        .map(|d| {
            let size_bytes = d.size.unwrap_or(0);
            let is_removable = d.is_removable.unwrap_or(false);
            let media_type = d.media_type.unwrap_or_else(|| "Unspecified".to_string());
            let device_kind = if is_removable {
                "usb_flash".to_string()
            } else {
                "external_usb_disk".to_string()
            };
            UsbDisk {
                disk_number: d.number,
                friendly_name: d
                    .friendly_name
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| format!("USB Disk {}", d.number)),
                serial_number: d.serial_number.unwrap_or_default(),
                size_bytes,
                size_human: format_bytes(size_bytes),
                bus_type: d.bus_type.unwrap_or_else(|| "Unknown".to_string()),
                media_type,
                is_removable,
                device_kind,
                partition_style: d.partition_style.unwrap_or_else(|| "RAW".to_string()),
                drive_letters: d.drive_letters.unwrap_or_default(),
                is_system: d.is_system.unwrap_or(false),
                is_boot: d.is_boot.unwrap_or(false),
                is_offline: d.is_offline.unwrap_or(false),
            }
        })
        .collect();

    Ok(result)
}

/// Lists ONLY safe USB disks (both USB flash drives and external USB HDDs/SSDs).
/// System disks, boot disks, C: disks, Disk 0, and non-USB disks are strictly excluded.
pub fn list_usb_disks() -> Result<Vec<UsbDisk>, String> {
    let all = query_all_disks()?;
    Ok(all
        .into_iter()
        .filter(|d| validate_disk_record(d).is_ok())
        .collect())
}

/// Re-queries live system disks and strictly validates `disk_number` before any write.
pub fn validate_target_disk(disk_number: u32) -> Result<UsbDisk, String> {
    if disk_number == 0 {
        return Err(
            "GÜVENLİK ENGELİ: Disk 0 (birincil sistem diski) hiçbir koşulda hedef seçilemez."
                .to_string(),
        );
    }

    let all = query_all_disks()?;
    let disk = all
        .into_iter()
        .find(|d| d.disk_number == disk_number)
        .ok_or_else(|| {
            format!(
                "Disk {} sistemde bulunamadı. USB aygıtının bağlı olduğundan emin olun.",
                disk_number
            )
        })?;

    validate_disk_record(&disk)?;
    Ok(disk)
}

/// Checks whether the current process is running with Windows Administrator privileges.
#[cfg(windows)]
pub fn is_elevated() -> bool {
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation: TOKEN_ELEVATION = zeroed();
        let mut return_length: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut _ as *mut _,
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut return_length,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    false
}

/// Relaunches the current executable with UAC elevation (`runas`).
#[cfg(windows)]
pub fn relaunch_as_admin() -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let exe = std::env::current_exe()
        .map_err(|e| format!("Uygulama yolu alınamadı: {}", e))?;

    let verb: Vec<u16> = OsStr::new("runas").encode_wide().chain(Some(0)).collect();
    let file: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();

    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };

    if (result as isize) <= 32 {
        return Err(
            "Yönetici olarak yeniden başlatma iptal edildi veya UAC izni reddedildi.".to_string(),
        );
    }

    Ok(())
}

#[cfg(not(windows))]
pub fn relaunch_as_admin() -> Result<(), String> {
    Err("Yönetici yükseltme yalnızca Windows üzerinde desteklenir.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_usb_disk(disk_number: u32) -> UsbDisk {
        UsbDisk {
            disk_number,
            friendly_name: "SanDisk Ultra USB 3.0".to_string(),
            serial_number: "ABC123456".to_string(),
            size_bytes: 32 * 1024 * 1024 * 1024,
            size_human: "32.00 GB".to_string(),
            bus_type: "USB".to_string(),
            media_type: "Unspecified".to_string(),
            is_removable: true,
            device_kind: "usb_flash".to_string(),
            partition_style: "GPT".to_string(),
            drive_letters: vec!["E:".to_string()],
            is_system: false,
            is_boot: false,
            is_offline: false,
        }
    }

    #[test]
    fn test_rejects_disk_zero_even_if_usb() {
        let mut disk = sample_usb_disk(0);
        disk.bus_type = "USB".to_string();
        let err = validate_disk_record(&disk).unwrap_err();
        assert!(err.contains("Disk 0"), "Expected Disk 0 rejection, got: {}", err);
    }

    #[test]
    fn test_rejects_system_disk() {
        let mut disk = sample_usb_disk(2);
        disk.is_system = true;
        let err = validate_disk_record(&disk).unwrap_err();
        assert!(err.contains("IsSystem"), "Expected IsSystem rejection, got: {}", err);
    }

    #[test]
    fn test_rejects_boot_disk() {
        let mut disk = sample_usb_disk(2);
        disk.is_boot = true;
        let err = validate_disk_record(&disk).unwrap_err();
        assert!(err.contains("IsBoot"), "Expected IsBoot rejection, got: {}", err);
    }

    #[test]
    fn test_rejects_c_drive_disk() {
        let mut disk = sample_usb_disk(2);
        disk.drive_letters = vec!["D:".to_string(), "c:".to_string()];
        let err = validate_disk_record(&disk).unwrap_err();
        assert!(err.contains("C:"), "Expected C: rejection, got: {}", err);
    }

    #[test]
    fn test_rejects_non_usb_disks() {
        for bus in ["NVMe", "SATA", "SCSI", "RAID", "SAS", "ATA", "Unknown"] {
            let mut disk = sample_usb_disk(1);
            disk.bus_type = bus.to_string();
            let err = validate_disk_record(&disk).unwrap_err();
            assert!(
                err.contains("USB"),
                "Expected non-USB rejection for {}, got: {}",
                bus,
                err
            );
        }
    }

    #[test]
    fn test_rejects_too_small_usb() {
        let mut disk = sample_usb_disk(2);
        disk.size_bytes = 2 * 1024 * 1024 * 1024;
        assert!(validate_disk_record(&disk).is_err());
    }

    #[test]
    fn test_accepts_usb_flash_and_external_usb_hdd() {
        let flash = sample_usb_disk(2);
        assert!(validate_disk_record(&flash).is_ok());

        let mut ext_hdd = sample_usb_disk(3);
        ext_hdd.friendly_name = "WD Elements 25A2 USB Device".to_string();
        ext_hdd.size_bytes = 1000 * 1024 * 1024 * 1024;
        ext_hdd.media_type = "HDD".to_string();
        ext_hdd.is_removable = false;
        ext_hdd.device_kind = "external_usb_disk".to_string();
        ext_hdd.drive_letters = vec!["F:".to_string()];
        assert!(validate_disk_record(&ext_hdd).is_ok());
    }

    #[test]
    fn test_validate_target_disk_immediately_blocks_zero() {
        let err = validate_target_disk(0).unwrap_err();
        assert!(err.contains("Disk 0"));
    }

    #[test]
    fn test_base64_utf16le_encoding() {
        // "abc" in UTF-16LE is 61 00 62 00 63 00 -> "YQBiAGMA"
        assert_eq!(encode_powershell_utf16le("abc"), "YQBiAGMA");
        // "a" in UTF-16LE is 61 00 -> "YQA="
        assert_eq!(encode_powershell_utf16le("a"), "YQA=");
        assert_eq!(encode_powershell_utf16le(""), "");
    }

    #[test]
    fn test_clean_powershell_error_strips_clixml() {
        let raw = r#"#< CLIXML <Objs Version="1.1.0.1" xmlns="http://schemas.microsoft.com/powershell/2004/04"><S S="Error">New-Partition : The disk has not been initialized._x000D__x000A_</S><S S="Error">FullyQualifiedErrorId : StorageWMI 41000 &amp; &quot;raw&quot;_x000D__x000A_</S></Objs>"#;
        let cleaned = clean_powershell_error(raw);
        assert!(!cleaned.contains("CLIXML"));
        assert!(!cleaned.contains("_x000D_"));
        assert!(cleaned.contains("New-Partition : The disk has not been initialized."));
        assert!(cleaned.contains("StorageWMI 41000 & \"raw\""));
        assert_eq!(clean_powershell_error("plain error"), "plain error");
    }
}
