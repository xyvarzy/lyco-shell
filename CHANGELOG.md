# Changelog

All notable changes to **Lyco Shell** are documented in this file.

## [1.3.0] - 2026-12-31

### Added
- **Notch Clipboard:** Tampilan grid kartu/kotak vertikal untuk file dan gambar dengan preview thumbnail berbasis WIC, ikon file untuk non-gambar, badge ekstensi di pojok kanan bawah, dan dukungan **OLE Drag-and-Drop keluar (`DoDragDrop`)**.
- **Notch Timer:** Input langsung durasi (jam/menit/detik) lewat keyboard dengan *hover-collapse guard*.
- **Notch Header:** Tooltip 2 baris pada **Search** (`Alt + Space`) dan **Gemini** (`Ctrl + Alt + Space`) dengan transisi *fade* halus.
- **Dock:** Opsi menu klik kanan **`Pin running app ›`** dengan dukungan aplikasi tray-only/UWP yang ditempatkan di grup kanan sebelah **Task Manager**.

### Changed
- **Notch Header:** Susunan simetris 2-2 (`[Home] [Settings]   < [tab fitur] >   [Search] [Gemini]`), mengeluarkan **Gemini** dari siklus `< >` dan `Ctrl + Alt + Arrow`.
- **Notch Root Home & Quick Control:** Redesign kolom kiri Root Home (Opsi A), aura kuning hangat dari bebek dan pojok kanan, aura biru atas/bawah yang lebih terang di Wi-Fi/Bluetooth/Audio (mengikuti aksen `lyco-settings`), rasio kolom Audio + App Mixer diseimbangkan (~50/50), serta penghapusan garis separator bawah di Wi-Fi dan Bluetooth.
- **Dock Icons:** Redesign prosedural Direct2D (*filled/duotone* + gradien) untuk **Recycle Bin** dan **Task Manager**, plus dukungan **hover magnification** dan **efek klik bounce** (tombol `^` tetap statis).

### Fixed
- Perbaikan bug *collapse-reopen* saat berpindah dari sub-view Wi-Fi/Bluetooth/Audio ke tab lain.
- Perbaikan tombol header yang sempat *blink* saat perpindahan tab (sekarang mengikuti lebar animasi per frame).
- Perbaikan lag/berat saat menutup Notch ketika operasi Wi-Fi sedang berlangsung.
- Perbaikan animasi *in/out* **Root Home** dan **Timer** agar mengikuti dimensi animasi per frame dan *clipping* rounded-rect secara *native*.

## [1.2.1]

### Fixed & Changed
- Pertahankan fallback `WM_DROPFILES` saat `uiAccess="true"` aktif (UIPI guard `self_rid > shell_rid`).
- Gate `dnd_diag_log` ke `#[cfg(debug_assertions)]` untuk menjaga kebersihan build release.
- Dukungan multi-monitor untuk Dock dan Notch serta penyimpanan API key terenkripsi berbasis Windows DPAPI.
