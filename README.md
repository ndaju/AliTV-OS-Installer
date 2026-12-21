# AliTV OS Installer

**AliTV 2.1 (Android TV 14 · x86_64 UEFI)** için geliştirilmiş, **Rust + Tauri v2 + Bun** tabanlı ve **Apple Liquid Glass (tvOS 26 / macOS 26)** tasarımlı yerel Windows UEFI USB / Harici Disk kurulum aracı.

---

## Özellikler

- **Otomatik ISO Algılama & GitHub Sürüm İndirme:**
  - Yerel `AliTV-ISO/` klasöründeki en güncel `AliTV-*-x86_64-UEFI.iso` dosyasını semantik sürüm sırasına göre otomatik olarak bulur.
  - GitHub Releases üzerinden son sürümü kontrol eder, indirir ve indirme/yerel seçim sonrası **SHA-256 bütünlük doğrulaması** yapar (`SHA256SUMS.txt` ile eşleştirme dahil).
  - İstenirse yerel bilgisayardan manuel `.iso` dosyası seçilebilir.
- **Rufus Tarzı Çift Yazma Modu (USB Bellek & Harici USB HDD/SSD):**
  - **UEFI FAT32 (Önerilen):** Hedef USB diski GPT olarak hazırlar, FAT32 bölümü oluşturur ve ISO içeriğini doğrudan UEFI önyüklenebilir yapıda kopyalar.
  - **Raw ISO / DD:** ISO imajını ham sektör düzeyinde doğrudan hedef USB diske yazar ve blok doğrulaması yapar.
  - Hem standart USB flash bellekleri hem de harici USB HDD/SSD diskleri destekler.
- **Sert Windows Sistem Diski Koruması:**
  - `Disk 0`, `IsSystem`, `IsBoot`, `C:\` sürücüsünü barındıran diskler ve USB dışı tüm veri yolları (`NVMe`, `SATA`, `SCSI`, `RAID`, `SAS`, `ATA`, `Unknown`) ile 4 GiB altındaki aygıtlar Rust çekirdeğinde kesin olarak engellenir.
  - Disk silme işleminden önce kullanıcıdan açıkça **`ERASE`** onay kodu istenir.
  - Gerçek diske dokunmadan tüm akışı test etmek için **Simülasyon (Dry-Run)** modu içerir.
  - Yönetici hakları gerekirse tek tıkla UAC üzerinden **Yönetici Olarak Yeniden Başlat** seçeneği sunar.
- **Apple Liquid Glass Arayüz & Dahili Türkçe Kurulum Rehberi:**
  - Yüksek kontrastlı frosted-glass kartlar, canlı hız/ETA/ilerleme çubuğu ve açılabilir işlem günlüğü.
  - Dahili **Nasıl Kullanılır** sekmesi: BIOS/UEFI açılış tuşları (`F2`, `F10`, `F12`, `ESC`), `Secure Boot: Disabled`, `UEFI: Enabled` ve kurulum konsolundaki `install` (`alongside` / `wipe`) adımları.

---

## Teknoloji Yığını

- **Çekirdek / Masaüstü Kabuğu:** Rust + [Tauri v2](https://v2.tauri.app/)
- **Ön Yüz & Paketleyici:** [Bun](https://bun.sh/) + TypeScript + Vite
- **Tasarım Dili:** Apple Liquid Glass (saf CSS, sıfır ağır UI çerçevesi)
- **Hedef Platform:** Windows 10 / 11 (x86_64)

---

## Kurulum ve Derleme

### Gereksinimler

- [Bun](https://bun.sh/) (`>= 1.1`)
- [Rust Toolchain](https://rustup.rs/) (`cargo`, `rustc`) + Windows MSVC Build Tools
- WebView2 Runtime (Windows 10/11'de varsayılan olarak bulunur)

### Bağımlılıkları Yükle

```bash
bun install
```

### Geliştirme Modunda Çalıştır

```bash
bun run tauri dev
```

### Üretim Derlemesi Al (Windows `.exe`)

```bash
# Tam paketleyici (NSIS / MSI) dahil:
bun run tauri build

# Yalnızca taşınabilir yürütülebilir dosya (src-tauri/target/release/alitv-os-installer.exe):
bun run tauri build --no-bundle
```

### Testler ve Doğrulama

```bash
# Ön yüz tip kontrolü ve derleme
bun run build

# Rust güvenlik ve birim testleri (sistem diski engelleme, semver, SHA-256, ERASE koruması)
cd src-tauri && cargo test
```

---

## Güvenlik Notu

Bu araç yalnızca USB veri yolu üzerindeki (`BusType == USB`), sistem/önyükleme bayrağı taşımayan ve `C:\` sürücüsünü içermeyen hedeflere yazma izni verir. Yine de hedef diski seçmeden önce disk adını ve boyutunu mutlaka kontrol edin.

---

## Lisans ve Kaynak

AliTV 2.1 projesi kapsamında geliştirilmiştir.
Kaynak deposu: <https://github.com/ndaju/AliTV-OS-Installer>
