# Winsland

Aplikasi desktop Winsland ringan untuk Windows berbasis Rust menggunakan **Win32 Layered Window**, **`tiny-skia`**, **`fontdue`**, dan **WinRT `UserNotificationListener`** tanpa WebView/Electron.

## Instalasi MSIX (Install + Jalan Otomatis Saat Logon)

Jalankan dari PowerShell (PowerShell 5.1 atau PowerShell 7):

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build-msix.ps1 -Install
```

Yang dilakukan script:

1. `cargo build --release`.
2. Menyiapkan layout MSIX di `target\msix\layout\` — exe, `AppxManifest.xml` (versi mengikuti parameter `-Version`), dan ikon MSIX yang di-resize otomatis dari `assets\icon-512.png` (`Square44x44Logo`, `Square150x150Logo`, `Square310x310Logo`, `Wide310x150Logo`, `StoreLogo`).
3. Mengunduh `Microsoft.Windows.SDK.BuildTools` dari NuGet ke `target\msix-tools` jika `makeappx.exe` / `signtool.exe` belum tersedia di system.
4. Pack ke `dist\Winsland_1.0.0.0_x64.msix` lalu tanda tangani dengan sertifikat self-signed development `CN=DevLocal` (disimpan di `target\msix\devcert.pfx`).
5. Dengan `-Install`: menambahkan sertifikat ke `LocalMachine\TrustedPeople` (akan muncul prompt **UAC** — klik Yes), lalu memasang paket dengan `Add-AppxPackage`.

Setelah terpasang:

- Muncul di **Start Menu** sebagai **Winsland** dengan ikon dari `assets\`.
- Terdaftar di **Settings → Apps → Installed apps** dan bisa di-uninstall seperti aplikasi biasa.
- **Autostart saat logon aktif** lewat `uap5:StartupTask` (`WinslandStartup`) di `appx\AppxManifest.xml`; user bisa mengubahnya di **Settings → Apps → Startup** atau Task Manager → Startup apps.
- Aplikasi punya *package identity*, sehingga izin `userNotificationListener` berlaku dan notifikasi Windows asli bisa dibaca.

Tanpa `-Install`, script hanya menghasilkan file `.msix` di `dist\` (bisa dipasang manual dengan `Add-AppxPackage -Path dist\Winsland_1.0.0.0_x64.msix` setelah sertifikat dipercaya).

### Alternatif development tanpa admin

Jika **Developer Mode** aktif, paket bisa didaftarkan langsung dari folder layout tanpa pack/sign/sertifikat:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\install-dev.ps1
```

> Mode ini menunjuk ke `target\msix\layout`. Jangan jalankan `cargo clean` selama paket masih terpasang; gunakan `scripts\build-msix.ps1 -Install` untuk instalasi permanen.

### Uninstall

```powershell
powershell -ExecutionPolicy Bypass -File scripts\uninstall.ps1
```

Atau manual: `Get-AppxPackage Winsland.Dev | Remove-AppxPackage`.

### Troubleshooting

- **0x800B0109 / sertifikat tidak dipercaya**: jalankan sekali sebagai Administrator:
  `certutil -addstore -f TrustedPeople target\msix\devcert.cer` (atau setujui UAC saat `-Install`).
- **Memakai sertifikat sendiri**: kirim `-CertPfx <path.pfx> -CertPassword <password>` dan pastikan `Publisher` di `appx\AppxManifest.xml` sama dengan Subject sertifikat.
- **Update versi**: naikkan `-Version` (format `a.b.c.d`), mis. `-Version 1.0.1.0`, lalu jalankan lagi dengan `-Install`.

## Cara Menjalankan (development)

```powershell
cargo run --release
```

Atau langsung `target\release\winsland.exe` (konsol sudah disembunyikan lewat `#![windows_subsystem = "windows"]`).

Setelah berjalan:
- Kapsul kecil akan muncul di bagian tengah atas layar.
- **Klik kanan** kapsul atau icon di **System Tray** (memakai `assets\app.ico`) untuk membuka menu (kirim notifikasi uji/demo, demo screenshot, toggle auto-hapus Action Center, pintasan izin notifikasi Windows & Do Not Disturb, atau keluar).
- **Hover** di atas notifikasi untuk menjeda timer; **klik kiri** saat notifikasi tampil untuk *expand*, klik kiri lagi untuk menutup / lanjut ke antrian berikutnya.
- **Screenshot Snipping Tool**: toast dari Snipping Tool dideteksi otomatis, lalu gambarnya ditampilkan sebagai thumbnail di kapsul (sumber: file terbaru di `Pictures\Screenshots`, fallback clipboard). Klik kapsul untuk melihat preview besar. Screenshot tampil 6 detik dan masuk antrean seperti notifikasi biasa. Coba lewat menu tray → **Demo Screenshot**.
- Hanya satu instance yang bisa berjalan (mutex `Local\WinslandSingleInstance`).

## Menggantikan Banner Notifikasi Bawaan Windows

1. Buka menu tray -> **Buka Pengaturan Do Not Disturb**, lalu aktifkan *Do Not Disturb / Jangan Ganggu* (atau matikan *Show notification banners* per aplikasi di Settings). Jangan matikan sakelar utama *Notifications* secara global agar `UserNotificationListener` tetap menerima notifikasi.
2. Aktifkan **Auto-Hapus dari Action Center** di menu tray jika ingin Action Center tetap bersih setelah notifikasi diambil oleh Winsland.
3. Jika titik status indikator berwarna **oranye**, buka **Buka Izin Notifikasi Windows** dari menu tray dan izinkan akses notifikasi untuk **Winsland** (instalasi MSIX diperlukan agar aplikasi muncul dengan package identity).

## Struktur File

- `src/` — kode aplikasi (`main.rs`, `notification.rs`, `renderer.rs`, `tray.rs`, `config.rs`).
- `assets/` — ikon sumber (`icon-512.png`, `app.ico` untuk tray) dan banner.
- `appx/AppxManifest.xml` — manifest MSIX (ikon, capability, startup task).
- `scripts/build-msix.ps1` — build + pack + sign + install MSIX.
- `scripts/install-dev.ps1` — registrasi loose layout untuk development.
- `scripts/uninstall.ps1` — uninstall paket.

## Kustomisasi

- Ukuran, warna, durasi tampil, kecepatan animasi, dan path font ada di `src/config.rs`.
- Identitas paket (`Name`, `Publisher`, `Version`) ada di `appx/AppxManifest.xml`.
