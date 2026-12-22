import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  InstallLogEvent,
  InstallProgressEvent,
  InstallResult,
  IsoInfo,
  ReleaseIsoInfo,
  SystemStatus,
  UsbDisk,
  VerifyResult,
  WriteMode,
} from "../types";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

const DEMO_ISO: IsoInfo = {
  path: "C:\\Users\\Bilgisayarım\\Desktop\\alitv 2.1\\AliTV-ISO\\AliTV-2.1.11-x86_64-UEFI.iso",
  filename: "AliTV-2.1.11-x86_64-UEFI.iso",
  version: "2.1.11",
  sizeBytes: 2_228_637_696,
  sizeHuman: "2.08 GB",
  expectedSha256: "e8f4c19a7b2d4018f5c93a61e208b7d4c319f8a2e641d9c0b572a183f4e0c9d1",
  source: "local",
};

const DEMO_DISKS: UsbDisk[] = [
  {
    diskNumber: 1,
    friendlyName: "SanDisk Ultra USB 3.2",
    serialNumber: "SD-ULTRA-001",
    sizeBytes: 31_029_460_992,
    sizeHuman: "28.90 GB",
    busType: "USB",
    mediaType: "Unspecified",
    isRemovable: true,
    deviceKind: "usb_flash",
    partitionStyle: "GPT",
    driveLetters: ["E:"],
    isSystem: false,
    isBoot: false,
    isOffline: false,
  },
  {
    diskNumber: 2,
    friendlyName: "Samsung Portable SSD T7",
    serialNumber: "SAMS-T7-500G",
    sizeBytes: 500_107_862_016,
    sizeHuman: "465.76 GB",
    busType: "USB",
    mediaType: "SSD",
    isRemovable: false,
    deviceKind: "external_usb_disk",
    partitionStyle: "GPT",
    driveLetters: ["F:"],
    isSystem: false,
    isBoot: false,
    isOffline: false,
  },
];

let demoProgressListeners: Array<(e: InstallProgressEvent) => void> = [];
let demoLogListeners: Array<(e: InstallLogEvent) => void> = [];

function nowTimestamp(): string {
  return new Date().toLocaleTimeString("tr-TR", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

function emitDemoProgress(payload: InstallProgressEvent) {
  for (const cb of demoProgressListeners) cb(payload);
}

function emitDemoLog(level: string, message: string) {
  for (const cb of demoLogListeners) cb({ timestamp: nowTimestamp(), level, message });
}

export async function subscribeInstallerEvents(
  onProgress: (event: InstallProgressEvent) => void,
  onLog: (event: InstallLogEvent) => void
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    demoProgressListeners.push(onProgress);
    demoLogListeners.push(onLog);
    return () => {
      demoProgressListeners = demoProgressListeners.filter((f) => f !== onProgress);
      demoLogListeners = demoLogListeners.filter((f) => f !== onLog);
    };
  }

  const unlistenProgress = await listen<InstallProgressEvent>("install-progress", (ev) => {
    onProgress(ev.payload);
  });
  const unlistenLog = await listen<InstallLogEvent | string>("install-log", (ev) => {
    if (typeof ev.payload === "string") {
      onLog({ timestamp: nowTimestamp(), level: "info", message: ev.payload });
    } else {
      onLog(ev.payload);
    }
  });

  return () => {
    unlistenProgress();
    unlistenLog();
  };
}

export async function getSystemStatus(): Promise<SystemStatus> {
  if (!isTauriRuntime()) {
    return {
      isElevated: false,
      appVersion: "2.1.8",
      defaultRepo: "ndaju/AliTV-OS-Installer",
      os: "windows",
    };
  }
  return invoke<SystemStatus>("get_system_status");
}

export async function detectLocalIso(): Promise<IsoInfo | null> {
  if (!isTauriRuntime()) {
    return DEMO_ISO;
  }
  return invoke<IsoInfo | null>("detect_local_iso");
}

export async function pickIsoFile(): Promise<IsoInfo | null> {
  if (!isTauriRuntime()) {
    emitDemoLog("info", "Önizleme modu: Yerel ISO seçici simüle edildi.");
    return { ...DEMO_ISO, source: "picked" };
  }
  return invoke<IsoInfo | null>("pick_iso_file");
}

export async function fetchLatestRelease(repo?: string): Promise<ReleaseIsoInfo> {
  if (!isTauriRuntime()) {
    return {
      available: true,
      repo: repo ?? "ndaju/AliTV-OS-Installer",
      tagName: "v2.1.11",
      releaseName: "AliTV 2.1.11 UEFI",
      assetName: DEMO_ISO.filename,
      downloadUrl: "https://github.com/ndaju/AliTV-OS-Installer/releases/latest",
      sizeBytes: DEMO_ISO.sizeBytes,
      sizeHuman: DEMO_ISO.sizeHuman,
      expectedSha256: DEMO_ISO.expectedSha256,
      htmlUrl: "https://github.com/ndaju/AliTV-OS-Installer/releases",
      message: "En güncel AliTV 2.1.11 sürümü bulundu.",
    };
  }
  return invoke<ReleaseIsoInfo>("fetch_latest_release", { repo: repo ?? null });
}

export async function downloadLatestIso(params: {
  url: string;
  destPath?: string | null;
  expectedSha256?: string | null;
}): Promise<IsoInfo> {
  if (!isTauriRuntime()) {
    emitDemoLog("info", `GitHub'dan indiriliyor: ${params.url}`);
    for (let p = 10; p <= 100; p += 30) {
      emitDemoProgress({
        stage: "downloading",
        percent: p,
        message: "GitHub'dan ISO indiriliyor…",
        bytesProcessed: Math.round((DEMO_ISO.sizeBytes * p) / 100),
        bytesTotal: DEMO_ISO.sizeBytes,
        speedMbPerSec: 42.6,
        etaSeconds: Math.max(0, Math.round((100 - p) / 4)),
        currentFile: DEMO_ISO.filename,
        dryRun: false,
      });
      await new Promise((r) => setTimeout(r, 180));
    }
    emitDemoLog("success", "AliTV-2.1.11-x86_64-UEFI.iso indirildi ve SHA-256 doğrulandı.");
    return { ...DEMO_ISO, source: "downloaded" };
  }
  return invoke<IsoInfo>("download_latest_iso", {
    url: params.url,
    destPath: params.destPath ?? null,
    expectedSha256: params.expectedSha256 ?? null,
  });
}

export async function verifyIso(path: string, expectedSha256: string | null): Promise<VerifyResult> {
  if (!isTauriRuntime()) {
    emitDemoLog("info", `SHA-256 hesaplanıyor: ${path}`);
    for (let p = 25; p <= 100; p += 25) {
      emitDemoProgress({
        stage: "verifying",
        percent: p,
        message: "SHA-256 bütünlüğü doğrulanıyor…",
        bytesProcessed: Math.round((DEMO_ISO.sizeBytes * p) / 100),
        bytesTotal: DEMO_ISO.sizeBytes,
        speedMbPerSec: 610.0,
        etaSeconds: Math.max(0, Math.round((100 - p) / 25)),
        currentFile: DEMO_ISO.filename,
        dryRun: false,
      });
      await new Promise((r) => setTimeout(r, 150));
    }
    const sha = expectedSha256 ?? DEMO_ISO.expectedSha256!;
    emitDemoLog("success", `SHA-256 eşleşti: ${sha.slice(0, 16)}…`);
    return {
      path,
      computedSha256: sha,
      expectedSha256,
      matched: expectedSha256 ? true : null,
      sizeBytes: DEMO_ISO.sizeBytes,
    };
  }
  return invoke<VerifyResult>("verify_iso", {
    path,
    expectedSha256,
  });
}

export async function listUsbDisks(): Promise<UsbDisk[]> {
  if (!isTauriRuntime()) {
    return DEMO_DISKS;
  }
  return invoke<UsbDisk[]>("list_usb_disks");
}

export async function startInstall(params: {
  isoPath: string;
  diskNumber: number;
  mode: WriteMode;
  confirmToken: string;
  dryRun: boolean;
}): Promise<InstallResult> {
  if (!isTauriRuntime()) {
    const disk = DEMO_DISKS.find((d) => d.diskNumber === params.diskNumber) ?? DEMO_DISKS[0];
    const modeLabel = params.mode === "uefi_fat32" ? "UEFI FAT32 (GPT + ALITV21)" : "Raw ISO / DD";
    emitDemoLog(
      "info",
      `${params.dryRun ? "[SIMÜLASYON] " : ""}Başlatılıyor: Disk #${params.diskNumber} • ${modeLabel}`
    );
    const steps: Array<[InstallProgressEvent["stage"], string, number, number, number]> = [
      ["preparing", "Güvenlik kontrolü: Windows sistem diski koruması doğrulandı", 12, 0, 18],
      [
        params.mode === "uefi_fat32" ? "partitioning" : "preparing",
        params.mode === "uefi_fat32"
          ? "GPT bölüm tablosu ve FAT32 (ALITV21) hazırlanıyor"
          : "Birimler ayrılıyor ve PhysicalDrive açılıyor",
        30,
        24.5,
        14,
      ],
      [
        params.mode === "uefi_fat32" ? "copying" : "writing",
        params.mode === "uefi_fat32"
          ? "/EFI ve /AliTV sistem dosyaları kopyalanıyor"
          : "ISO sektörleri doğrudan yazılıyor (1 MiB blok)",
        68,
        84.2,
        6,
      ],
      ["flushing", "Önbellek boşaltılıyor ve SHA-256 doğrulaması yapılıyor", 92, 145.0, 2],
      ["done", "Kurulum medyası başarıyla hazırlandı!", 100, 0, 0],
    ];
    for (const [stage, message, percent, speedMbPerSec, etaSeconds] of steps) {
      emitDemoProgress({
        stage,
        percent,
        message,
        bytesProcessed: Math.round((DEMO_ISO.sizeBytes * percent) / 100),
        bytesTotal: DEMO_ISO.sizeBytes,
        speedMbPerSec,
        etaSeconds,
        currentFile: stage === "copying" ? "AliTV/system.sfs" : null,
        dryRun: params.dryRun,
      });
      emitDemoLog(percent === 100 ? "success" : "info", message);
      await new Promise((r) => setTimeout(r, 300));
    }
    return {
      success: true,
      dryRun: params.dryRun,
      mode: params.mode,
      diskNumber: params.diskNumber,
      diskName: disk.friendlyName,
      bytesWritten: DEMO_ISO.sizeBytes,
      elapsedSeconds: 1.5,
      verified: true,
      message: params.dryRun
        ? "Simülasyon (Dry-Run) başarıyla tamamlandı — diske hiçbir veri yazılmadı."
        : "AliTV kurulum medyası başarıyla hazırlandı!",
    };
  }

  return invoke<InstallResult>("start_install", {
    isoPath: params.isoPath,
    diskNumber: params.diskNumber,
    mode: params.mode,
    confirmToken: params.confirmToken,
    dryRun: params.dryRun,
  });
}

export async function relaunchAsAdmin(): Promise<void> {
  if (!isTauriRuntime()) {
    emitDemoLog(
      "warn",
      "Önizleme modu: Yönetici olarak yeniden başlatma yalnızca Tauri masaüstü uygulamasında çalışır."
    );
    return;
  }
  await invoke<void>("relaunch_as_admin");
}
