use chrono::Local;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

pub const EVENT_INSTALL_PROGRESS: &str = "install-progress";
pub const EVENT_INSTALL_LOG: &str = "install-log";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallProgressEvent {
    pub stage: String,
    pub percent: f64,
    pub message: String,
    pub bytes_processed: u64,
    pub bytes_total: u64,
    pub speed_mb_per_sec: f64,
    pub eta_seconds: Option<u64>,
    pub current_file: Option<String>,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallLogEvent {
    pub timestamp: String,
    pub level: String,
    pub message: String,
}

pub fn emit_progress(app: &AppHandle, event: InstallProgressEvent) {
    let _ = app.emit(EVENT_INSTALL_PROGRESS, event);
}

pub fn emit_log(app: &AppHandle, level: &str, message: impl Into<String>) {
    let payload = InstallLogEvent {
        timestamp: Local::now().format("%H:%M:%S").to_string(),
        level: level.to_string(),
        message: message.into(),
    };
    let _ = app.emit(EVENT_INSTALL_LOG, payload);
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.2} TB", b / TB)
    } else if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{} B", bytes)
    }
}
