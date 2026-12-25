import "./styles/liquid-glass.css";
import { icons } from "./icons";
import {
  detectLocalIso,
  downloadLatestIso,
  fetchLatestRelease,
  getSystemStatus,
  isTauriRuntime,
  listUsbDisks,
  pickIsoFile,
  relaunchAsAdmin,
  startInstall,
  subscribeInstallerEvents,
  verifyIso,
} from "./api/tauriBridge";
import type {
  IsoInfo,
  LogEntry,
  SystemStatus,
  TabId,
  UsbDisk,
  VerifyStatus,
  WriteMode,
} from "./types";

interface AppState {
  activeTab: TabId;
  systemStatus: SystemStatus;
  iso: IsoInfo | null;
  verifyStatus: VerifyStatus;
  verifiedSha256: string | null;
  disks: UsbDisk[];
  selectedDiskNumber: number | null;
  writeMode: WriteMode;
  dryRun: boolean;
  isBusy: boolean;
  isLoadingDisks: boolean;
  progressStage: string;
  progressPercent: number;
  progressSpeedMbps: number | null;
  progressEtaSeconds: number | null;
  logsExpanded: boolean;
  logs: LogEntry[];
  confirmModalOpen: boolean;
  confirmInput: string;
}

const state: AppState = {
  activeTab: "install",
  systemStatus: {
    isElevated: false,
    appVersion: "2.1.8",
    defaultRepo: "ndaju/AliTV-OS-Installer",
    os: "windows",
  },
  iso: null,
  verifyStatus: "idle",
  verifiedSha256: null,
  disks: [],
  selectedDiskNumber: null,
  writeMode: "uefi_fat32",
  dryRun: false,
  isBusy: false,
  isLoadingDisks: false,
  progressStage: "Hazır — ISO ve hedef USB diski seçip işlemi başlatabilirsiniz.",
  progressPercent: 0,
  progressSpeedMbps: null,
  progressEtaSeconds: null,
  logsExpanded: false,
  logs: [],
  confirmModalOpen: false,
  confirmInput: "",
};

function nowTime(): string {
  return new Date().toLocaleTimeString("tr-TR", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

function appendLog(level: LogEntry["level"], message: string, customTime?: string): void {
  state.logs.push({ time: customTime || nowTime(), level, message });
  if (state.logs.length > 250) {
    state.logs.shift();
  }
}

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let idx = 0;
  let val = bytes;
  while (val >= 1024 && idx < units.length - 1) {
    val /= 1024;
    idx++;
  }
  return `${val.toFixed(idx >= 3 ? 2 : 1)} ${units[idx]}`;
}

function formatEta(seconds: number | null): string {
  if (seconds === null || !Number.isFinite(seconds) || seconds <= 0) return "—";
  const m = Math.floor(seconds / 60);
  const s = Math.floor(seconds % 60);
  return m > 0 ? `${m} dk ${s} sn` : `${s} sn`;
}

function getSelectedDisk(): UsbDisk | null {
  if (state.selectedDiskNumber === null) return null;
  return state.disks.find((d) => d.diskNumber === state.selectedDiskNumber) ?? null;
}

function getDiskBadge(disk: UsbDisk): { label: string; isFlash: boolean } {
  const isFlash = disk.deviceKind === "usb_flash" || disk.isRemovable;
  return {
    label: isFlash ? "USB Bellek" : "Harici USB Disk",
    isFlash,
  };
}

function renderVerifyPill(): string {
  switch (state.verifyStatus) {
    case "verifying":
      return `<span class="pill pill-blue">SHA-256 Doğrulanıyor…</span>`;
    case "verified":
      return `<span class="pill pill-green">${icons.checkCircle} SHA-256 Doğrulandı</span>`;
    case "mismatch":
      return `<span class="pill pill-red">${icons.alertTriangle} SHA-256 Eşleşmedi</span>`;
    case "no_expected":
      return `<span class="pill pill-amber">${icons.info} Hash Hesaplandı (Referans Yok)</span>`;
    case "error":
      return `<span class="pill pill-red">${icons.alertTriangle} Doğrulama Hatası</span>`;
    default:
      if (state.iso?.expectedSha256) {
        return `<span class="pill pill-blue">${icons.shieldCheck} SHA-256 Referansı Hazır</span>`;
      }
      return `<span class="pill">Doğrulanmadı</span>`;
  }
}

function renderInstallTab(): string {
  const selectedDisk = getSelectedDisk();
  const canStart = Boolean(state.iso && selectedDisk && !state.isBusy);

  const elevationBanner = !state.systemStatus.isElevated
    ? `
      <div class="warning-banner" role="alert">
        <div class="warning-banner-left">
          ${icons.alertTriangle}
          <div>
            <div class="warning-banner-title">Yönetici (Administrator) Yetkisi Gerekli</div>
            <div class="warning-banner-text">
              Gerçek USB disk biçimlendirme ve yazdırma için yönetici yetkisi gerekir. Simülasyon (Dry-Run) modu yetkisiz de çalışır.
            </div>
          </div>
        </div>
        <button class="btn btn-amber btn-sm" id="btn-relaunch-admin">
          ${icons.lock} Yönetici Olarak Yeniden Başlat
        </button>
      </div>
    `
    : "";

  const isoContent = state.iso
    ? `
      <div class="iso-summary">
        <div class="iso-main">
          <div class="iso-icon-box">${icons.disc}</div>
          <div class="iso-details">
            <div class="iso-filename">${escapeHtml(state.iso.filename)}</div>
            <div class="iso-meta">
              <span class="pill pill-blue">v${escapeHtml(state.iso.version)}</span>
              <span>${escapeHtml(state.iso.sizeHuman || formatBytes(state.iso.sizeBytes))}</span>
              ${
                state.verifiedSha256 || state.iso.expectedSha256
                  ? `<span>SHA-256: <code>${escapeHtml(
                      (state.verifiedSha256 ?? state.iso.expectedSha256 ?? "").slice(0, 16)
                    )}…</code></span>`
                  : ""
              }
            </div>
            <div class="iso-path" title="${escapeHtml(state.iso.path)}">${escapeHtml(state.iso.path)}</div>
          </div>
        </div>
        ${renderVerifyPill()}
      </div>
    `
    : `
      <div class="disk-empty">
        Henüz bir AliTV ISO kalıbı algılanmadı. Aşağıdan GitHub'dan indirebilir veya yerel bir <code>.iso</code> dosyası seçebilirsiniz.
      </div>
    `;

  const diskCards =
    state.disks.length > 0
      ? `
        <div class="disk-grid">
          ${state.disks
            .map((disk) => {
              const badge = getDiskBadge(disk);
              const selected = disk.diskNumber === state.selectedDiskNumber;
              const letters =
                disk.driveLetters.length > 0 ? disk.driveLetters.join(", ") : "Harf atanmamış";
              return `
                <button
                  type="button"
                  class="disk-card ${selected ? "selected" : ""}"
                  data-disk-number="${disk.diskNumber}"
                  ${state.isBusy ? "disabled" : ""}
                >
                  <div class="disk-card-top">
                    <span class="pill ${badge.isFlash ? "pill-blue" : "pill-green"}">
                      ${badge.isFlash ? icons.usb : icons.hardDrive}
                      ${badge.label}
                    </span>
                    <span class="pill">Disk #${disk.diskNumber}</span>
                  </div>
                  <div class="disk-model">${escapeHtml(disk.friendlyName)}</div>
                  <div class="disk-meta">
                    <span><strong>${escapeHtml(disk.sizeHuman || formatBytes(disk.sizeBytes))}</strong></span>
                    <span>•</span>
                    <span>Sürücü: ${escapeHtml(letters)}</span>
                    <span>•</span>
                    <span>${escapeHtml(disk.busType)}</span>
                  </div>
                </button>
              `;
            })
            .join("")}
        </div>
      `
      : `
        <div class="disk-empty">
          Bağlı USB bellek veya harici USB disk bulunamadı. USB sürücünüzü takıp <strong>Yenile</strong> butonuna tıklayın.
        </div>
      `;

  const speedText =
    state.progressSpeedMbps && state.progressSpeedMbps > 0
      ? `${state.progressSpeedMbps.toFixed(1)} MB/sn`
      : "—";

  const logsHtml = state.logsExpanded
    ? `
      <div class="log-console" id="log-console">
        ${
          state.logs.length > 0
            ? state.logs
                .map(
                  (entry) => `
                  <div class="log-line ${entry.level}">
                    <span class="log-time">[${escapeHtml(entry.time)}]</span>
                    <span>${escapeHtml(entry.message)}</span>
                  </div>
                `
                )
                .join("")
            : `<div class="log-line"><span class="log-time">[--:--:--]</span><span>Henüz işlem kaydı yok.</span></div>`
        }
      </div>
    `
    : "";

  return `
    ${elevationBanner}

    <section class="glass-card">
      <div class="card-header">
        <div class="card-title-group">
          <div class="step-badge">1</div>
          <div>
            <h2 class="card-title">AliTV ISO Kaynağı</h2>
            <p class="card-subtitle">En güncel yerel UEFI kalıbı otomatik algılanır veya GitHub Releases üzerinden indirilir.</p>
          </div>
        </div>
      </div>
      ${isoContent}
      <div class="action-row">
        <button class="btn btn-primary btn-sm" id="btn-download-iso" ${state.isBusy ? "disabled" : ""}>
          ${icons.download} GitHub'dan En Güncelini İndir
        </button>
        <button class="btn btn-sm" id="btn-pick-iso" ${state.isBusy ? "disabled" : ""}>
          ${icons.folder} Yerel ISO Seç
        </button>
        <button class="btn btn-sm" id="btn-verify-iso" ${!state.iso || state.isBusy ? "disabled" : ""}>
          ${icons.shieldCheck} SHA-256 Doğrula
        </button>
      </div>
    </section>

    <section class="glass-card">
      <div class="card-header">
        <div class="card-title-group">
          <div class="step-badge">2</div>
          <div>
            <h2 class="card-title">Hedef Disk (USB Bellek / Harici HDD)</h2>
            <p class="card-subtitle">Yalnızca güvenli USB veri yolu üzerindeki çıkarılabilir veya harici diskler listelenir.</p>
          </div>
        </div>
        <button class="btn btn-sm" id="btn-refresh-disks" ${state.isBusy || state.isLoadingDisks ? "disabled" : ""}>
          ${icons.refresh} ${state.isLoadingDisks ? "Taranıyor…" : "Yenile"}
        </button>
      </div>

      <div class="shield-callout">
        ${icons.shieldCheck}
        <span><strong>Windows sistem diski otomatik korumalıdır</strong> — Disk 0, IsSystem, IsBoot, C: sürücüsü ve dahili NVMe/SATA diskler asla yazılamaz.</span>
      </div>

      ${diskCards}

      <div class="mode-section">
        <div class="mode-label">Yazma Kipi</div>
        <div class="segmented-control" role="radiogroup" aria-label="Yazma Kipi">
          <button
            type="button"
            class="segment-btn ${state.writeMode === "uefi_fat32" ? "active" : ""}"
            data-write-mode="uefi_fat32"
            ${state.isBusy ? "disabled" : ""}
          >
            <span class="segment-title">UEFI FAT32 <span class="pill pill-green">Önerilen</span></span>
            <span class="segment-desc">USB bellekler ve harici USB HDD/SSD'ler için GPT + FAT32 ALITV21 + SHA-256 doğrulamalı kopyalama (Rufus hatalarına kesin çözüm).</span>
          </button>
          <button
            type="button"
            class="segment-btn ${state.writeMode === "raw_dd" ? "active" : ""}"
            data-write-mode="raw_dd"
            ${state.isBusy ? "disabled" : ""}
          >
            <span class="segment-title">Raw ISO / DD</span>
            <span class="segment-desc">Standart USB bellekler için doğrudan sektör düzeyinde 1 MiB bloklarla birebir ISO yazımı.</span>
          </button>
        </div>
      </div>
    </section>

    <section class="glass-card">
      <div class="card-header">
        <div class="card-title-group">
          <div class="step-badge">3</div>
          <div>
            <h2 class="card-title">Yazdırma & Canlı İlerleme</h2>
            <p class="card-subtitle">Gerçek yazdırma öncesinde güvenlik onayı istenir; dilerseniz Simülasyon (Dry-Run) ile güvenle test edin.</p>
          </div>
        </div>
      </div>

      <div class="write-controls">
        <button class="btn btn-primary btn-lg" id="btn-start-install" ${canStart ? "" : "disabled"}>
          ${icons.play} ${state.isBusy ? "İşlem Sürüyor…" : "Kurulum Medyasını Hazırla"}
        </button>

        <label class="toggle-wrap">
          <input type="checkbox" id="toggle-dry-run" ${state.dryRun ? "checked" : ""} ${state.isBusy ? "disabled" : ""} />
          <span class="toggle-track"><span class="toggle-thumb"></span></span>
          <span>Simülasyon (Dry-Run)</span>
        </label>
      </div>

      <div class="progress-box">
        <div class="progress-header">
          <span class="progress-step" id="progress-step-text">${escapeHtml(state.progressStage)}</span>
          <div class="progress-metrics">
            <span><strong id="progress-pct-text">${Math.round(state.progressPercent)}%</strong></span>
            <span id="progress-speed-text">${speedText}</span>
            <span id="progress-eta-text">Kalan: ${formatEta(state.progressEtaSeconds)}</span>
          </div>
        </div>
        <div class="progress-track">
          <div
            id="progress-fill-bar"
            class="progress-fill ${state.isBusy ? "running" : ""}"
            style="width: ${Math.max(0, Math.min(100, state.progressPercent))}%"
          ></div>
        </div>
      </div>

      <div class="log-section">
        <button type="button" class="log-toggle-btn" id="btn-toggle-logs">
          <span style="display:inline-flex;align-items:center;gap:8px;">
            ${icons.terminal} <span id="log-count-label">Canlı İşlem Günlüğü (${state.logs.length} satır)</span>
          </span>
          <span style="transform:rotate(${state.logsExpanded ? "180deg" : "0deg"});transition:transform 0.2s ease;">
            ${icons.chevronDown}
          </span>
        </button>
        ${logsHtml}
      </div>
    </section>
  `;
}

function renderGuideTab(): string {
  const steps = [
    {
      num: 1,
      title: "En güncel AliTV ISO kalıbını seç veya indir",
      desc: "Kurulum sekmesinde yerel AliTV-2.1.14-x86_64-UEFI.iso dosyası otomatik olarak bulunur. Dilerseniz GitHub'dan en güncel sürümü tek tıkla indirebilir ve SHA-256 bütünlüğünü doğrulayabilirsiniz.",
      chips: ["AliTV-2.1.14-x86_64-UEFI.iso", "SHA-256 Doğrulama"],
    },
    {
      num: 2,
      title: "USB bellek veya harici USB diski bağla",
      desc: "UEFI FAT32 (Önerilen) kipi hem USB belleklerde hem harici USB HDD/SSD'lerde GPT + FAT32 ALITV21 oluşturarak Rufus kaynaklı kopyalama ve önyükleme hatalarını tamamen ortadan kaldırır. Raw ISO / DD kipi ise standart USB bellekler için doğrudan sektör yazımı yapar.",
      chips: ["UEFI FAT32 (Önerilen)", "Raw ISO / DD", "Harici USB HDD Desteği"],
    },
    {
      num: 3,
      title: "Hedef PC'de BIOS / UEFI Boot menüsünü aç",
      desc: "Bilgisayarı yeniden başlatın ve üretici logosu görünürken Boot menüsü tuşuna basın. UEFI önyüklemenin sorunsuz çalışması için Secure Boot kapalı, UEFI Boot açık olmalıdır.",
      chips: ["F2", "F10", "F12", "ESC", "Secure Boot: Disabled", "UEFI: Enabled"],
    },
    {
      num: 4,
      title: "Kurulum konsolunda install komutunu çalıştır",
      desc: "AliTV kurulum konsolu açıldığında install yazıp Enter'a basın. Mevcut AliTV kurulumunu data.img verilerini koruyarak güncellemek için update, mevcut işletim sisteminizin yanına kurmak için alongside, tüm diski temizleyip kurmak için wipe seçeneğini seçin.",
      chips: ["install", "update (data.img korur)", "alongside (mevcut OS yanına)", "wipe (tüm diske)"],
    },
    {
      num: 5,
      title: "USB'yi çıkar ve yeniden başlat",
      desc: "Kurulum tamamlandığında USB belleği çıkarıp bilgisayarı yeniden başlatın. AliTV 2.1 + AliOne Liquid Glass TV arayüzü otomatik olarak açılır ve kullanıma hazırdır!",
      chips: ["AliTV 2.1", "AliOne Liquid Glass UI", "Otomatik Başlatma"],
    },
  ];

  return `
    <div class="guide-list">
      ${steps
        .map(
          (step) => `
          <article class="glass-card guide-card">
            <div class="guide-number">${step.num}</div>
            <div>
              <h3 class="guide-title">Adım ${step.num}: ${escapeHtml(step.title)}</h3>
              <p class="guide-desc">${escapeHtml(step.desc)}</p>
              <div class="chip-row">
                ${step.chips.map((c) => `<span class="kbd-chip">${escapeHtml(c)}</span>`).join("")}
              </div>
            </div>
          </article>
        `
        )
        .join("")}
    </div>
  `;
}

function renderAboutTab(): string {
  return `
    <div class="about-grid">
      <article class="glass-card">
        <div class="about-card-head">
          <div class="about-icon green">${icons.shieldCheck}</div>
          <h3 class="card-title">Çok Katmanlı Sistem Diski Koruması</h3>
        </div>
        <p class="about-text">
          AliTV OS Installer, yanlışlıkla Windows diskinizi silmenizi önlemek için Rust çekirdeğinde katı güvenlik kuralları uygular:
        </p>
        <ul class="about-list">
          <li><strong>Disk 0</strong> her koşulda engellenir.</li>
          <li><strong>IsSystem</strong> veya <strong>IsBoot</strong> işaretli diskler reddedilir.</li>
          <li><strong>C:</strong> sürücüsünü barındıran diskler ve <strong>USB dışı</strong> (NVMe/SATA) veri yolları yazmaya kapalıdır.</li>
          <li>Gerçek yazma öncesi hedef disk için <code>ERASE</code> onay belirteci zorunludur.</li>
        </ul>
      </article>

      <article class="glass-card">
        <div class="about-card-head">
          <div class="about-icon">${icons.lock}</div>
          <h3 class="card-title">SHA-256 Bütünlük Doğrulaması</h3>
        </div>
        <p class="about-text">
          Her ISO dosyası akışlı (streaming) <code>sha2</code> motoruyla doğrulanır; <code>SHA256SUMS.txt</code> referansı varsa otomatik karşılaştırılır.
        </p>
        <ul class="about-list">
          <li>Bozuk veya yarım inmiş ISO dosyalarının yazılmasını engeller.</li>
          <li>UEFI FAT32 kipinde kopyalanan kritik <code>/AliTV</code> ve <code>/EFI</code> dosyaları yazım sonrası tekrar kontrol edilir.</li>
          <li>Simülasyon (Dry-Run) kipi diske dokunmadan tüm akışı test etmenizi sağlar.</li>
        </ul>
      </article>

      <article class="glass-card">
        <div class="about-card-head">
          <div class="about-icon">${icons.cpu}</div>
          <h3 class="card-title">Rust + Tauri v2 + Bun Mimarisi</h3>
        </div>
        <p class="about-text">
          Yüksek performanslı native Windows çekirdeği ile modern Apple Liquid Glass masaüstü deneyimini birleştirir:
        </p>
        <ul class="about-list">
          <li><strong>Arka Uç:</strong> Rust + Tauri v2 + native Windows CIM/PhysicalDrive I/O</li>
          <li><strong>Ön Yüz:</strong> Bun + TypeScript + Vite + Liquid Glass CSS</li>
          <li><strong>Uygulama Sürümü:</strong> v${escapeHtml(state.systemStatus.appVersion)}</li>
        </ul>
      </article>

      <article class="glass-card">
        <div class="about-card-head">
          <div class="about-icon">${icons.externalLink}</div>
          <h3 class="card-title">Açık Kaynak & GitHub</h3>
        </div>
        <p class="about-text">
          AliTV OS Installer açık kaynaklıdır. En güncel sürümler, kaynak kodu ve ISO yayınları için resmi GitHub deposunu ziyaret edebilirsiniz.
        </p>
        <a
          class="repo-link"
          href="https://github.com/ndaju/AliTV-OS-Installer"
          target="_blank"
          rel="noopener noreferrer"
        >
          ${icons.externalLink} github.com/ndaju/AliTV-OS-Installer
        </a>
      </article>
    </div>
  `;
}

function renderConfirmModal(): string {
  if (!state.confirmModalOpen) return "";
  const disk = getSelectedDisk();
  if (!disk) return "";
  const isMatch = state.confirmInput === "ERASE";
  const letters = disk.driveLetters.length > 0 ? disk.driveLetters.join(", ") : "Harf yok";
  const modeLabel =
    state.writeMode === "uefi_fat32" ? "UEFI FAT32 (GPT + ALITV21)" : "Raw ISO / DD";

  return `
    <div class="modal-backdrop" id="confirm-modal-backdrop" role="dialog" aria-modal="true" aria-labelledby="modal-title">
      <div class="modal-card">
        <div class="modal-header">
          <div class="modal-title-wrap">
            <div class="modal-danger-icon">${icons.alertTriangle}</div>
            <h2 class="modal-title" id="modal-title">Güvenlik Onayı — Disk Silinecek</h2>
          </div>
          <button type="button" class="modal-close" id="btn-modal-close" aria-label="Kapat">
            ${icons.x}
          </button>
        </div>

        <div class="modal-disk-box">
          <div class="modal-disk-name">${escapeHtml(disk.friendlyName)}</div>
          <div class="modal-disk-sub">
            Disk #${disk.diskNumber} • ${escapeHtml(disk.sizeHuman || formatBytes(disk.sizeBytes))} • Sürücü: ${escapeHtml(letters)} • ${modeLabel}
          </div>
        </div>

        <p class="modal-warning-text">
          Bu işlem seçili USB disk üzerindeki <strong>tüm bölümleri ve verileri kalıcı olarak silecektir</strong>. Windows sistem diskiniz otomatik koruma altındadır, ancak hedef USB diski doğru seçtiğinizden emin olun.
        </p>

        <label class="modal-input-label" for="confirm-erase-input">
          Devam etmek için aşağıya büyük harflerle <code>ERASE</code> yazın:
        </label>
        <input
          id="confirm-erase-input"
          class="modal-input"
          type="text"
          autocomplete="off"
          spellcheck="false"
          placeholder="ERASE"
          value="${escapeHtml(state.confirmInput)}"
        />

        <div class="modal-actions">
          <button type="button" class="btn" id="btn-modal-cancel">Vazgeç</button>
          <button type="button" class="btn btn-danger" id="btn-modal-confirm" ${isMatch ? "" : "disabled"}>
            ${icons.alertTriangle} Sil ve Yazdır
          </button>
        </div>
      </div>
    </div>
  `;
}

function getHeaderInfo(): { title: string; subtitle: string } {
  switch (state.activeTab) {
    case "guide":
      return {
        title: "Nasıl Kullanılır",
        subtitle: "AliTV 2.1 kurulum medyasını hazırlama ve hedef bilgisayara kurma rehberi",
      };
    case "about":
      return {
        title: "Güvenlik & Hakkında",
        subtitle: "Sistem diski koruma mimarisi, SHA-256 doğrulama ve proje bilgileri",
      };
    default:
      return {
        title: "Kurulum (Yazdır)",
        subtitle: "AliTV 2.1 UEFI önyüklenebilir USB bellek veya harici USB disk oluşturun",
      };
  }
}

function render(): void {
  const root = document.getElementById("app");
  if (!root) return;

  const header = getHeaderInfo();
  const bodyHtml =
    state.activeTab === "install"
      ? renderInstallTab()
      : state.activeTab === "guide"
        ? renderGuideTab()
        : renderAboutTab();

  root.innerHTML = `
    <div class="app-shell">
      <aside class="glass-panel sidebar">
        <div class="brand-header">
          <div class="brand-icon">${icons.tvSpark}</div>
          <div>
            <div class="brand-title">AliTV OS Installer</div>
            <div class="brand-subtitle">Liquid Glass UEFI Yazıcı</div>
          </div>
        </div>

        <nav class="nav-list" aria-label="Ana Menü">
          <button type="button" class="nav-item ${state.activeTab === "install" ? "active" : ""}" data-tab="install">
            ${icons.disc} <span>Kurulum (Yazdır)</span>
          </button>
          <button type="button" class="nav-item ${state.activeTab === "guide" ? "active" : ""}" data-tab="guide">
            ${icons.book} <span>Nasıl Kullanılır</span>
          </button>
          <button type="button" class="nav-item ${state.activeTab === "about" ? "active" : ""}" data-tab="about">
            ${icons.info} <span>Güvenlik & Hakkında</span>
          </button>
        </nav>

        <div class="sidebar-spacer"></div>

        <div class="sidebar-status">
          <div class="status-row">
            <span class="status-label">Yetki</span>
            <span class="status-value">
              <span class="status-dot ${state.systemStatus.isElevated ? "green" : "amber"}"></span>
              ${state.systemStatus.isElevated ? "Yönetici" : "Standart"}
            </span>
          </div>
          <div class="status-row">
            <span class="status-label">Disk Koruması</span>
            <span class="status-value">
              <span class="status-dot green"></span> Aktif
            </span>
          </div>
          <div class="status-row">
            <span class="status-label">Çalışma Ortamı</span>
            <span class="status-value">
              <span class="status-dot blue"></span>
              ${isTauriRuntime() ? "Tauri Native" : "Önizleme"}
            </span>
          </div>
        </div>

        <div class="sidebar-footer">
          <span>AliTV 2.1</span>
          <span>v${escapeHtml(state.systemStatus.appVersion)}</span>
        </div>
      </aside>

      <main class="glass-panel workspace">
        <header class="workspace-header">
          <div>
            <h1 class="workspace-title">${header.title}</h1>
            <p class="workspace-subtitle">${header.subtitle}</p>
          </div>
          <span class="pill ${state.systemStatus.isElevated ? "pill-green" : "pill-amber"}">
            ${icons.shieldCheck}
            ${state.systemStatus.isElevated ? "Yönetici Modu" : "Standart Mod"}
          </span>
        </header>

        <div class="workspace-scroll" id="workspace-scroll">
          ${bodyHtml}
        </div>
      </main>
    </div>
    ${renderConfirmModal()}
  `;

  bindEvents();
}

function bindEvents(): void {
  document.querySelectorAll<HTMLButtonElement>("[data-tab]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const tab = btn.dataset.tab as TabId | undefined;
      if (tab && tab !== state.activeTab) {
        state.activeTab = tab;
        render();
      }
    });
  });

  document.getElementById("btn-relaunch-admin")?.addEventListener("click", async () => {
    try {
      await relaunchAsAdmin();
    } catch (err) {
      appendLog("error", `Yönetici olarak yeniden başlatılamadı: ${String(err)}`);
      render();
    }
  });

  document.getElementById("btn-download-iso")?.addEventListener("click", handleDownloadIso);
  document.getElementById("btn-pick-iso")?.addEventListener("click", handlePickIso);
  document.getElementById("btn-verify-iso")?.addEventListener("click", handleVerifyIso);
  document.getElementById("btn-refresh-disks")?.addEventListener("click", refreshDisks);

  document.querySelectorAll<HTMLButtonElement>("[data-disk-number]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const num = Number(btn.dataset.diskNumber);
      if (Number.isFinite(num)) {
        state.selectedDiskNumber = num;
        render();
      }
    });
  });

  document.querySelectorAll<HTMLButtonElement>("[data-write-mode]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const mode = btn.dataset.writeMode as WriteMode | undefined;
      if (mode) {
        state.writeMode = mode;
        render();
      }
    });
  });

  document.getElementById("toggle-dry-run")?.addEventListener("change", (ev) => {
    const input = ev.currentTarget as HTMLInputElement;
    state.dryRun = input.checked;
    render();
  });

  document.getElementById("btn-toggle-logs")?.addEventListener("click", () => {
    state.logsExpanded = !state.logsExpanded;
    render();
    const logEl = document.getElementById("log-console");
    if (logEl) logEl.scrollTop = logEl.scrollHeight;
  });

  document.getElementById("btn-start-install")?.addEventListener("click", () => {
    if (!state.iso || !getSelectedDisk() || state.isBusy) return;
    if (state.dryRun) {
      void executeInstall("ERASE");
    } else {
      state.confirmInput = "";
      state.confirmModalOpen = true;
      render();
      const input = document.getElementById("confirm-erase-input") as HTMLInputElement | null;
      input?.focus();
    }
  });

  const closeModal = () => {
    state.confirmModalOpen = false;
    state.confirmInput = "";
    render();
  };

  document.getElementById("btn-modal-close")?.addEventListener("click", closeModal);
  document.getElementById("btn-modal-cancel")?.addEventListener("click", closeModal);
  document.getElementById("confirm-modal-backdrop")?.addEventListener("click", (ev) => {
    if (ev.target === ev.currentTarget) closeModal();
  });

  document.getElementById("confirm-erase-input")?.addEventListener("input", (ev) => {
    const input = ev.currentTarget as HTMLInputElement;
    state.confirmInput = input.value;
    const confirmBtn = document.getElementById("btn-modal-confirm") as HTMLButtonElement | null;
    if (confirmBtn) {
      confirmBtn.disabled = state.confirmInput !== "ERASE";
    }
  });

  document.getElementById("confirm-erase-input")?.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter" && state.confirmInput === "ERASE") {
      ev.preventDefault();
      state.confirmModalOpen = false;
      state.confirmInput = "";
      render();
      void executeInstall("ERASE");
    }
  });

  document.getElementById("btn-modal-confirm")?.addEventListener("click", () => {
    if (state.confirmInput !== "ERASE") return;
    state.confirmModalOpen = false;
    state.confirmInput = "";
    render();
    void executeInstall("ERASE");
  });
}

async function handleDownloadIso(): Promise<void> {
  if (state.isBusy) return;
  state.isBusy = true;
  state.progressStage = "GitHub Releases kontrol ediliyor…";
  state.progressPercent = 4;
  state.logsExpanded = true;
  render();

  try {
    const release = await fetchLatestRelease(state.systemStatus.defaultRepo);
    if (!release.available || !release.downloadUrl) {
      state.progressStage = release.message || "GitHub'da henüz yayınlanmış bir ISO sürümü yok.";
      state.progressPercent = 0;
      appendLog("warn", state.progressStage);
      return;
    }

    appendLog("info", `Yayın bulundu: ${release.tagName ?? ""} (${release.assetName ?? "ISO"})`);
    const downloaded = await downloadLatestIso({
      url: release.downloadUrl,
      expectedSha256: release.expectedSha256 ?? null,
    });
    state.iso = downloaded;
    state.verifyStatus = downloaded.expectedSha256 ? "verified" : "idle";
    state.verifiedSha256 = downloaded.expectedSha256;
    state.progressStage = "ISO indirildi ve doğrulandı.";
    state.progressPercent = 100;
    appendLog("success", `ISO hazır: ${downloaded.filename}`);
  } catch (err) {
    state.progressStage = "İndirme tamamlanamadı.";
    appendLog("error", `GitHub indirme hatası: ${String(err)}`);
  } finally {
    state.isBusy = false;
    render();
  }
}

async function handlePickIso(): Promise<void> {
  if (state.isBusy) return;
  try {
    const picked = await pickIsoFile();
    if (picked) {
      state.iso = picked;
      state.verifyStatus = "idle";
      state.verifiedSha256 = null;
      appendLog("info", `Yerel ISO seçildi: ${picked.filename}`);
      render();
    }
  } catch (err) {
    appendLog("error", `ISO seçimi başarısız: ${String(err)}`);
    render();
  }
}

async function handleVerifyIso(): Promise<void> {
  if (!state.iso || state.isBusy) return;
  state.isBusy = true;
  state.verifyStatus = "verifying";
  state.progressStage = "SHA-256 bütünlük doğrulaması yapılıyor…";
  state.progressPercent = 5;
  render();

  try {
    const res = await verifyIso(state.iso.path, state.iso.expectedSha256);
    state.verifiedSha256 = res.computedSha256;
    if (res.matched === true) {
      state.verifyStatus = "verified";
      state.progressStage = "SHA-256 doğrulaması başarılı.";
      appendLog("success", `SHA-256 doğrulandı: ${res.computedSha256}`);
    } else if (res.matched === false) {
      state.verifyStatus = "mismatch";
      state.progressStage = "UYARI: SHA-256 özeti eşleşmedi!";
      appendLog(
        "error",
        `SHA-256 uyuşmazlığı! Beklenen: ${res.expectedSha256}, Bulunan: ${res.computedSha256}`
      );
    } else {
      state.verifyStatus = "no_expected";
      state.progressStage = "SHA-256 hesaplandı (referans dosyası yok).";
      appendLog("info", `SHA-256 hesaplandı: ${res.computedSha256}`);
    }
    state.progressPercent = 100;
  } catch (err) {
    state.verifyStatus = "error";
    state.progressStage = "SHA-256 doğrulama hatası.";
    appendLog("error", `SHA-256 hatası: ${String(err)}`);
  } finally {
    state.isBusy = false;
    render();
  }
}

async function refreshDisks(): Promise<void> {
  state.isLoadingDisks = true;
  render();
  try {
    const disks = await listUsbDisks();
    state.disks = disks;
    if (
      state.selectedDiskNumber === null ||
      !disks.some((d) => d.diskNumber === state.selectedDiskNumber)
    ) {
      state.selectedDiskNumber = disks.length > 0 ? disks[0].diskNumber : null;
    }
    appendLog("info", `${disks.length} adet güvenli USB disk bulundu.`);
  } catch (err) {
    appendLog("error", `USB diskleri listelenemedi: ${String(err)}`);
  } finally {
    state.isLoadingDisks = false;
    render();
  }
}

async function executeInstall(confirmToken: string): Promise<void> {
  const disk = getSelectedDisk();
  if (!state.iso || !disk || state.isBusy) return;

  state.isBusy = true;
  state.logsExpanded = true;
  state.progressPercent = 2;
  state.progressSpeedMbps = null;
  state.progressEtaSeconds = null;
  state.progressStage = state.dryRun
    ? "Simülasyon (Dry-Run) başlatılıyor…"
    : "Kurulum medyası hazırlanıyor…";
  render();

  try {
    const res = await startInstall({
      isoPath: state.iso.path,
      diskNumber: disk.diskNumber,
      mode: state.writeMode,
      confirmToken,
      dryRun: state.dryRun,
    });
    state.progressPercent = res.success ? 100 : state.progressPercent;
    state.progressStage = res.message || "Kurulum medyası başarıyla hazırlandı!";
    appendLog(res.success ? "success" : "error", state.progressStage);
  } catch (err) {
    const errMsg = String(err);
    state.progressStage = "İşlem hata nedeniyle durduruldu.";
    const lastLog = state.logs.length > 0 ? state.logs[state.logs.length - 1] : null;
    if (!lastLog || !lastLog.message.includes(errMsg)) {
      appendLog("error", `Yazdırma hatası: ${errMsg}`);
    }
  } finally {
    state.isBusy = false;
    render();
    void refreshDisks();
  }
}

async function bootstrap(): Promise<void> {
  window.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape" && state.confirmModalOpen) {
      state.confirmModalOpen = false;
      state.confirmInput = "";
      render();
    }
  });

  await subscribeInstallerEvents(
    (progress) => {
      state.progressStage = progress.message || progress.stage;
      state.progressPercent = progress.percent;
      state.progressSpeedMbps = progress.speedMbPerSec > 0 ? progress.speedMbPerSec : null;
      state.progressEtaSeconds = progress.etaSeconds ?? null;
      const stepEl = document.getElementById("progress-step-text");
      const pctEl = document.getElementById("progress-pct-text");
      const speedEl = document.getElementById("progress-speed-text");
      const etaEl = document.getElementById("progress-eta-text");
      const fillEl = document.getElementById("progress-fill-bar");
      if (stepEl && pctEl && speedEl && etaEl && fillEl) {
        stepEl.textContent = state.progressStage;
        pctEl.textContent = `${Math.round(state.progressPercent)}%`;
        speedEl.textContent =
          state.progressSpeedMbps && state.progressSpeedMbps > 0
            ? `${state.progressSpeedMbps.toFixed(1)} MB/sn`
            : "—";
        etaEl.textContent = `Kalan: ${formatEta(state.progressEtaSeconds)}`;
        fillEl.style.width = `${Math.max(0, Math.min(100, state.progressPercent))}%`;
        fillEl.classList.toggle("running", state.isBusy);
      } else {
        render();
      }
    },
    (log) => {
      const level =
        log.level === "warn" || log.level === "error" || log.level === "success"
          ? log.level
          : "info";
      appendLog(level, log.message, log.timestamp);
      const countEl = document.getElementById("log-count-label");
      if (countEl) {
        countEl.textContent = `Canlı İşlem Günlüğü (${state.logs.length} satır)`;
      }
      const logEl = document.getElementById("log-console");
      if (logEl) {
        if (state.logs.length === 1) {
          logEl.innerHTML = "";
        }
        const entry = state.logs[state.logs.length - 1];
        const line = document.createElement("div");
        line.className = `log-line ${entry.level}`;
        line.innerHTML = `<span class="log-time">[${escapeHtml(entry.time)}]</span><span>${escapeHtml(entry.message)}</span>`;
        logEl.appendChild(line);
        while (logEl.children.length > 250 && logEl.firstChild) {
          logEl.removeChild(logEl.firstChild);
        }
        logEl.scrollTop = logEl.scrollHeight;
      } else if (!state.isBusy) {
        render();
      }
    }
  );

  render();

  try {
    state.systemStatus = await getSystemStatus();
  } catch (err) {
    appendLog("warn", `Sistem durumu alınamadı: ${String(err)}`);
  }

  try {
    state.iso = await detectLocalIso();
    if (state.iso) {
      appendLog("info", `Yerel ISO algılandı: ${state.iso.filename}`);
    }
  } catch (err) {
    appendLog("warn", `Yerel ISO taranamadı: ${String(err)}`);
  }

  await refreshDisks();
  render();
}

void bootstrap();
