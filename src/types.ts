export type TabId = "install" | "guide" | "about";

export type WriteMode = "uefi_fat32" | "raw_dd";

export type VerifyStatus = "idle" | "verifying" | "verified" | "mismatch" | "no_expected" | "error";

export interface SystemStatus {
  isElevated: boolean;
  appVersion: string;
  defaultRepo: string;
  os: string;
}

export interface IsoInfo {
  path: string;
  filename: string;
  version: string;
  sizeBytes: number;
  sizeHuman: string;
  expectedSha256: string | null;
  source: "local" | "picked" | "downloaded" | string;
}

export interface ReleaseIsoInfo {
  available: boolean;
  repo: string;
  tagName?: string | null;
  releaseName?: string | null;
  publishedAt?: string | null;
  assetName?: string | null;
  downloadUrl?: string | null;
  sizeBytes?: number | null;
  sizeHuman?: string | null;
  expectedSha256?: string | null;
  htmlUrl?: string | null;
  message: string;
}

export interface VerifyResult {
  path: string;
  computedSha256: string;
  expectedSha256: string | null;
  matched: boolean | null;
  sizeBytes: number;
}

export interface UsbDisk {
  diskNumber: number;
  friendlyName: string;
  serialNumber: string;
  sizeBytes: number;
  sizeHuman: string;
  busType: string;
  mediaType: string;
  isRemovable: boolean;
  deviceKind: "usb_flash" | "external_usb_disk" | string;
  partitionStyle: string;
  driveLetters: string[];
  isSystem: boolean;
  isBoot: boolean;
  isOffline: boolean;
}

export interface InstallResult {
  success: boolean;
  dryRun: boolean;
  mode: string;
  diskNumber: number;
  diskName: string;
  bytesWritten: number;
  elapsedSeconds: number;
  verified: boolean;
  message: string;
}

export interface InstallProgressEvent {
  stage:
    | "idle"
    | "downloading"
    | "verifying"
    | "preparing"
    | "partitioning"
    | "formatting"
    | "mounting"
    | "copying"
    | "writing"
    | "flushing"
    | "done"
    | "error"
    | string;
  percent: number;
  message: string;
  bytesProcessed: number;
  bytesTotal: number;
  speedMbPerSec: number;
  etaSeconds: number | null;
  currentFile: string | null;
  dryRun: boolean;
}

export interface InstallLogEvent {
  timestamp: string;
  level: "info" | "warn" | "error" | "success" | string;
  message: string;
}

export interface LogEntry {
  time: string;
  level: "info" | "warn" | "error" | "success";
  message: string;
}
