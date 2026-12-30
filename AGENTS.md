# AGENTS.md — Lyco Shell Context & Working Rules

Single source of truth untuk kontributor dan AI coding assistant yang bekerja di repository `lyco-shell`.

---

## 1. Gambaran Proyek & Tech Stack

- **`lyco-shell`** (root crate): Utilitas desktop Windows berupa **Notch** (top bar interaktif) dan **Dock** (pengganti taskbar bergaya minimalis) berbasis **Rust** + Win32 / Direct2D / DirectWrite.
- **`lyco-settings`** (`lyco-settings/`): Aplikasi pendamping untuk konfigurasi berbasis **Tauri v2** (Rust backend di `lyco-settings/src-tauri/`) + frontend **React 18 / TypeScript / Vite / Tailwind CSS**.
- **Versi stabil terakhir:** `v1.2.1` (sudah di-merge & ditag di `main`).
- **Installer:** Inno Setup (`installer/lyco-shell.iss`), dibantu skrip di `scripts/` (`build-installer.ps1`, `deploy.ps1`, `setup-cert.ps1`).

---

## 2. Struktur Direktori & File Penting

- **`src/win32/dock.rs`** & **`src/win32/dock/multimon.rs`**: Rendering, layout, centering, dan dukungan multi-monitor untuk Dock.
- **`src/win32/dpapi.rs`** & **`lyco-settings/src-tauri/src/dpapi.rs`**: Enkripsi/dekripsi penyimpanan API key aman berbasis Windows DPAPI.
- **`src/win32/system_status.rs`**, **`tray.rs`**, **`appbar.rs`**, **`dock_preview.rs`**: Integrasi status sistem, system tray, appbar, dan preview jendela Dock.
- **`src/notch/`**:
  - `src/notch/window.rs` & `src/notch/window/multimon.rs`: Window lifecycle, hover/peek behavior, dan multi-monitor Notch.
  - `src/notch/renderer.rs` & `src/notch/state.rs`: Rendering UI dan state management Notch.
  - `src/notch/chat.rs`, `src/notch/translate.rs`, `src/notch/tasks.rs`, `src/notch/focus.rs`, `src/notch/lyrics.rs`, `src/notch/notif.rs`, `src/notch/sysmon.rs`: Modul produktivitas & integrasi Notch.
- **`src/spotlight/`**: Launcher / search (`actions.rs`, `indexer.rs`, `search.rs`, `window.rs`).
- **`installer/lyco-shell.iss`**: Skrip Inno Setup untuk build installer (`lyco-shell-setup-v<version>.exe`).
- **`build.rs`** & **`lyco-shell.exe.manifest`**: Embed icon dan manifest `uiAccess="true"` pada build release Windows.

---

## 3. Keputusan Arsitektur & UX Aktif (Branch: `feat/minimal-dock-notch-qc`)

- **Minimal Dock:**
  - Calendar dan Quick Control dihapus dari Dock.
  - Dock hanya menyisakan: **Windows/Start**, **pinned apps**, **opened apps**, shortcut **Recycle Bin**, shortcut **Task Manager**, dan **hidden icon tray (`^`)**.
- **Notch Home (Quick Control):**
  - Quick Control dipindahkan ke halaman **Home** pada Notch (terbuka via *hover*), terpisah dari tab produktivitas (Media, Todo/Calendar, Timer, Notepad, Clipboard, Translate, AI Bar).
- **Layout Home Utama (2 Kolom):**
  - **Kiri:** Maskot bebek, sapaan, jam, tanggal, dan hint `Ask AI • Ctrl+Alt+Space`.
  - **Kanan:** Grid 2×2 (**Wi-Fi** split button, **Bluetooth** split button, **DND** toggle, **Battery/Performance**) + 2 slider (**Brightness**, **Volume**) + tombol **Settings**.
- **Sub-View Wi-Fi & Bluetooth (Full Home Swap):**
  - Saat panah `>` pada tombol Wi-Fi/Bluetooth diklik, seluruh area di bawah tab bar Notch diganti menjadi halaman daftar jaringan/perangkat:
    - **Header:** Tombol kembali `‹`, judul, dan toggle On/Off.
    - **Body:** Daftar scrollable (expand inline untuk input password Wi-Fi).
    - **Footer:** Tautan `Open Network Settings ›` / `Open Bluetooth Settings ›`.
- **Auto-Reset & Hover Guard:**
  - Saat Notch *collapse*, state otomatis kembali ke root Home.
  - Saat input password Wi-Fi sedang fokus, *hover-collapse* wajib ditahan agar Notch tidak menutup sendiri saat pengguna mengetik.

---

## 4. Aturan & Batasan Wajib (Do Not Break)

- **UIPI & Drag-and-Drop:** Pertahankan guard `self_rid > shell_rid` agar ketika `uiAccess="true"` aktif, drag-and-drop ke Notch tetap menggunakan fallback `WM_DROPFILES` (bukan OLE DnD yang terblokir UIPI).
- **Release Hygiene:** `dnd_diag_log` harus tetap di-gate dengan `#[cfg(debug_assertions)]` agar tidak menulis log diagnostik di build release.
- **Upgrade Safety:**
  - **Jangan pernah mengubah `AppId`** (`{{8F4C2A1E-9B7D-4E3A-A1C5-6D2E8F0B4C91}`) di `installer/lyco-shell.iss` agar *in-place upgrade* dari `v1.2.0` ke versi lebih baru tetap mulus.
  - Pastikan pembacaan config di `dpapi.rs` (`src/win32/dpapi.rs` & `lyco-settings/src-tauri/src/dpapi.rs`) tetap kompatibel/aman terhadap format config lama.

---

## 5. Perintah Build & Verifikasi

### `lyco-shell` (Root)
- **Check cepat (dev):**
  ```powershell
  cargo check
  ```
- **Run dev lokal (tanpa `uiAccess` manifest, agar bisa jalan tanpa code-signing):**
  ```powershell
  $env:LYCO_DEV_NO_UIACCESS="1"; cargo run
  ```
- **Release build lokal tanpa `uiAccess` (untuk pengujian lokal):**
  ```powershell
  $env:LYCO_DEV_NO_UIACCESS="1"; cargo build --release
  ```
- **Release build produksi (dengan `uiAccess="true"` manifest untuk installer / signed binary):**
  ```powershell
  Remove-Item Env:LYCO_DEV_NO_UIACCESS -ErrorAction SilentlyContinue
  cargo build --release
  ```

### `lyco-settings` (`lyco-settings/`)
- **Type-check & build frontend:**
  ```powershell
  cd lyco-settings
  npm run build
  ```
- **Check Rust backend Tauri:**
  ```powershell
  cd lyco-settings\src-tauri
  cargo check
  ```
- **Build release Tauri app:**
  ```powershell
  cd lyco-settings
  npm run tauri build
  ```

### Catatan Git Workflow
- Selalu kerjakan perubahan fitur di branch fitur (`feat/minimal-dock-notch-qc`), bukan langsung di `main`.
- Commit perubahan kecil secara berkala sebelum berpindah model atau AI coding assistant agar state kerja tetap bersih dan mudah dilacak.
