# lyco-shell Specification

## 1. Tujuan & Batasan

`lyco-shell` adalah **Desktop Shell Overlay** ringan dan native untuk Windows 11 yang berjalan di atas `explorer.exe` (BUKAN pengganti shell penuh).
Target utama:

- Animasi 60/144fps yang responsif, bebas patah-patah, dan terasa native seperti macOS menggunakan **Damped Spring Physics** + **GPU Compositing**.
- RAM idle < 15 MB, RAM aktif < 35 MB, single-process (`lyco-shell.exe`).
- Tidak memodifikasi atau mematikan `explorer.exe` maupun Taskbar bawaan Windows.

## 2. Arsitektur Modul

- `src/anim/`: **Pure Rust (`#![forbid(unsafe_code)]`)**, dilarang mengimpor crate `windows`. Berisi solver _Damped Spring Physics_ (stiffness, damping, mass, velocity, interruptible target switching) dan unit test matematis.
- `src/win32/`: Seluruh kode `unsafe` Win32, DPI Awareness (`PerMonitorAwareV2`), `RegisterHotKey`, Direct3D11 + DXGI SwapChain (`DXGI_ALPHA_MODE_PREMULTIPLIED`) + DirectComposition + Direct2D + DirectWrite, serta `DwmRegisterThumbnail` dan enumerasi jendela.
- `src/shell/`: State machine overlay (Hidden, Opening, Open, Closing), orkestrasi daftar jendela, dan koordinasi antara input/hotkey dengan loop animasi.
- `src/main.rs`: Inisialisasi `tracing` (stderr + `lyco-shell.log` tanpa ANSI), `std::panic::set_hook`, DPI awareness, dan entry point.

## 3. Prinsip Animasi Smooth (Wajib)

1. **Jangan animasikan posisi `HWND` dengan `SetWindowPos` per frame.** Gunakan jendela overlay transparan statis (`WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP`) dan animasikan panel di dalam GPU via transformasi Direct2D.
2. **VSync-locked rendering:** Sinkronisasi frame menggunakan `IDXGISwapChain1::Present(1, 0)` atau `DwmFlush()`, BUKAN `WM_TIMER`. Saat animasi selesai (_settled_), loop render HARUS berhenti (0% CPU/GPU saat idle).
3. **Interruptible Spring Physics:** Jika user membatalkan/menutup overlay di tengah animasi, spring harus berbalik arah dengan mulus mempertahankan _velocity_ terakhir tanpa lompatan visual.

## 4. Keamanan & Stabilitas

- Emergency exit hotkey: `Ctrl + Shift + Alt + Q` (wajib selalu aktif dan melepas semua resource/hook via RAII guard).
- Seluruh callback FFI Win32 wajib dibungkus `std::panic::catch_unwind`.
- Hormati batasan UIPI Windows: kegagalan pada jendela Administrator tidak boleh menyebabkan panic.

## 5. Roadmap Milestone

- **Milestone 1.1 (Fondasi Overlay + Spring Slide-in):**
  Logging, panic hook, DPI awareness, emergency quit (`Ctrl + Shift + Alt + Q`), `src/anim/` spring solver + unit tests, jendela overlay DirectComposition + Direct2D transparan di sisi kiri monitor aktif, dan hotkey uji (`Ctrl + Shift + Alt + Space`) untuk toggle animasi slide-in/slide-out panel rounded dark glass yang interruptible dan 0% CPU saat idle.
- **Milestone 1.2 (Window Enumeration + `DwmRegisterThumbnail`):**
  Enumerasi & filter jendela aktif (adaptasi logika `lyco-wm`), menampilkan daftar kartu aplikasi di panel kiri lengkap dengan judul, highlight pilihan, dan _live preview_ via `DwmRegisterThumbnail` yang tersinkronisasi dengan animasi spring.
- **Milestone 1.3 (Alt+Tab Interception):**
  Low-level keyboard hook (`WH_KEYBOARD_LL`) untuk menangkap `Alt + Tab` / `Alt + Shift + Tab` (memicu panel slide-in kiri), navigasi cepat, dan aktivasi jendela saat `Alt` dilepas.
- **Milestone 2.1 (Overview / Mission Control):**
  Mode fullscreen overlay (dipicu hotkey yang di-map dari Windows 11 3-finger swipe up) yang menggunakan ulang mesin Direct2D + Spring + `DwmRegisterThumbnail` untuk menampilkan grid jendela dengan animasi zoom-out.
