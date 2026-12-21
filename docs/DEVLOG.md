# lyco-shell — Technical Devlog & Architecture Handoff

> **Stack Inti:** Rust (Edition 2024) · `windows = "0.101.0"` (Win32 API, COM/WIC, Core Audio, Native Wi-Fi, DWM) · Direct3D 11 + DXGI Flip-Sequential + **DirectComposition** + **Direct2D** + **DirectWrite** · `serde` + `toml` (`config.toml`). Zero GUI framework pihak ketiga; 100% *user-space* tanpa DLL injection.

---

## 1. Arsitektur & Peta File Saat Ini (`src/`)

| File | Fungsi Utama |
|---|---|
| `src/main.rs` | Entry point, inisialisasi `tracing`, COM STA guard, dan menjalankan `ShellApp`. |
| `src/config.rs` | Persistensi `config.toml` (`AppConfig`, `PinnedApp` dengan `aumid`, `hidden_taskbar_pins`), serta auto-import & deteksi perubahan live folder Windows Taskbar `.lnk` (`IShellLinkW` + `IPersistFile`). |
| `src/shell/mod.rs` | Koordinator utama (`ShellApp`): event loop `DwmFlush`, Mode Normal Pop-In, Stage Manager + animasi Dual-Swap, GNOME Overview, `SetWinEventHook`, `MinimizedWakeMask`, dan dispatch `DockAction`. |
| `src/anim/mod.rs`, `src/anim/layout.rs` | Integrator fisika *damped spring* (critically damped & underdamped bouncy) dan kalkulasi layout grid/card Overview & Switcher. |
| `src/win32/dock.rs` | **Intellihide Floating Bottom Dock** (DirectComposition transparan, pill `44 px`, `16 px` corner radius, tombol Start, Pinned + Running Apps, cosine magnification, lifecycle enter/exit bounce, expandable bouncy tray drawer, context menu kontekstual, reposisi overflow `^` & Control Center `Win+A`, watchdog `Shell_TrayWnd`, dan DWM `DWMWCP_ROUND`). |
| `src/win32/system_status.rs` | Polling status sistem ringan (~1.5s saat laci terbuka): Wi-Fi (`wlanapi.dll`) / Ethernet / Offline, Core Audio (`IAudioEndpointVolume` + `PKEY_Device_FriendlyName`), Baterai (`GetSystemPowerStatus` + estimasi waktu), jam 2 baris, mapping glyph `Segoe Fluent Icons`, dan trigger `Win+A`/`Win+N`/`Win+B`. |
| `src/win32/renderer.rs` | Renderer Direct2D/DirectWrite/DirectComposition untuk Alt+Tab Switcher & GNOME Overview (termasuk dock Overview & thumbnail). |
| `src/win32/thumbnail.rs` | Wrapper DWM Thumbnail (`DwmRegisterThumbnail` / `DwmUpdateThumbnailProperties`) untuk live preview jendela. |
| `src/win32/enum_windows.rs` | Enumerasi jendela desktop valid (dengan blacklist kelas overlay & `LycoShellBottomDockWindow`) dan filter cloak/toolwindow. |
| `src/win32/keyboard_hook.rs`, `src/win32/hotkey.rs` | Low-level keyboard hook (`LYCO_INJECTED_TAG`) & global hotkey (`Ctrl+Shift+Alt+S/O/D/T/Q`). |
| `src/win32/desktops.rs`, `src/win32/window.rs`, `src/win32/mod.rs` | Utilitas virtual desktop, jendela overlay utama, dan re-export modul Win32. |

---

## 2. Fitur yang Sudah Selesai & Stabil

- **Window Management Core:** Alt+Tab Mode Normal Pop-In, Stage Manager + animasi Dual-Swap (off-screen clamp + filter minimize 350 ms + `MinimizedWakeMask`), dan GNOME Overview (`Win+Tab`).
- **Floating Bottom Dock (`src/win32/dock.rs`):**
  - Desain pill monokrom (`44 px` tinggi, `4 px` margin bawah, `16 px` corner radius, kanvas `112 px` untuk headroom animasi & tooltip).
  - Tema `Solid` & `Transparent` (`Ctrl+Shift+Alt+D`), tombol Start Windows 11, divider dinamis, **Intellihide** anti-ketimpa (bedakan Maximized vs Fullscreen sejati) + hover-to-wake di tepi bawah.
  - Animasi cosine magnification + dynamic slot spacing ala Task View, serta lifecycle smooth `Entering` / `Present` / `Exiting` (`slot_weight` + spring bounce, 0% CPU saat idle).
  - **Pinned Apps persisten (`config.toml`)** + auto-import & live sync `.lnk` dari `User Pinned\TaskBar` (~3 detik), klik kiri/tengah/kanan (Pin/Unpin/Open New Window).
  - Toggle sembunyikan Taskbar Windows (`Ctrl+Shift+Alt+T`) dengan watchdog `100 ms` + safety restore saat keluar.
- **System Tray, Quick Settings & Native Polish:**
  - Ikon dinamis **`Segoe Fluent Icons`** (Wi-Fi 4 level / Ethernet / Offline, Volume Mute/Low/Med/High, Baterai 11 step normal & charging, Chevron `>`/`<`/`^`/`v`, Lonceng notifikasi).
  - **Native-style hover tooltip** (delay `350 ms`, radius `9 px`) untuk Network (SSID), Sound (friendly device name + %/Muted), dan Battery (% + sisa waktu / charging).
  - **Context menu klik kanan kontekstual** per ikon tray (Volume, Network, Battery, Clock, Bell), per ikon app (Pin/Unpin), dan area kosong Dock (Task Manager, Taskbar Settings, Stage Manager, Hide Taskbar, Cycle Theme, Open Config, Quit) dengan **Dark Mode otomatis** (`uxtheme.dll` ordinal `135` & `136`).
  - **Reposisi popup native:** Hidden Icons (`^` ↔ `v`, toggle tutup via `VK_ESCAPE`) tepat di atas tombol `^`, dan Control Center (`Win+A`) dikunci di tengah atas Dock selama 1.2 detik (`10 ms` polling, threshold `> 2 px`).
  - **Native Rounded Corners (`DWMWCP_ROUND`):** Diterapkan ke jendela Win32 lawas yang visible, non-maximized, non-fullscreen (dilacak via `rounded_hwnds`, di-reset saat closed/maximized).

---

## 3. Win32 Gotchas & Bug Kritis yang Sudah Dipecahkan (Pantang Dirusak)

1. **Cross-Process Click-Through Anti-Stuck:**
   - `WM_NCHITTEST -> HTTRANSPARENT` saja **tidak** meneruskan klik lintas proses. Jendela Dock wajib memakai `WS_EX_LAYERED` dan men-toggle `WS_EX_TRANSPARENT`.
   - `set_click_through()` wajib membaca `GetWindowLongPtrW(hwnd, GWL_EXSTYLE)` secara aktual, dan setiap perubahan **wajib** diikuti `SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED)` untuk me-flush cache style Win32 & Z-order.
   - Cek kursor pakai `ScreenToClient` terhadap `layout.pill_rect` dengan toleransi vertikal sampai tepi bawah layar (`DOCK_WINDOW_HEIGHT_PX`), dan wajib re-sync setelah `TrackPopupMenuEx`, `ShowWindow(SW_SHOWNOACTIVATE)`, dan setiap frame `tick_and_render`. Timer `TIMER_ID_EDGE_POLL` tidak boleh dimatikan sebelum `Drop`.
2. **Pipeline Ikon UWP / Store / MSIX (`ApplicationFrameHost.exe`):**
   - `ApplicationFrameHost.exe` sering muncul sebelum child `Windows.UI.Core.CoreWindow` menempel. Gunakan `EnumChildWindows` + `GetApplicationUserModelId` dengan **retry otomatis** (5× tiap 280 ms) — **jangan pernah** men-cache ikon generik host atau memakai `"applicationframehost.exe"` sebagai cache key.
   - Simpan `hwnd_aumid_cache: HashMap<isize, String>` bersifat **sticky** (hanya hapus saat jendela benar-benar tutup / `!IsWindow`), karena Windows melepas `CoreWindow` saat UWP di-minimize (mencegah ikon Settings turun menjadi huruf inisial `"S"`).
   - `load_aumid_icon_bitmap` mencoba `SIIGBF_BIGGERSIZEOK | SIIGBF_ICONONLY` lalu retry `SIIGBF_BIGGERSIZEOK` saja (wajib untuk inbox app seperti Settings/Store).
   - `warm_icons()` wajib mengembalikan `bool` saat ada bitmap baru (`None -> Some`) dan langsung memicu redraw tanpa menunggu `WM_MOUSEMOVE`.
   - Untuk `PinnedApp`, selalu prioritaskan load & cache ikon via `aumid` (`shell:AppsFolder\<aumid>`) sebelum `pinned.path` (hindari akses folder terproteksi `WindowsApps`), dan pertahankan **auto-heal** pengisian `aumid` ke `config.toml` saat app Store cocok.
3. **Batasan Arsitektur Keras:**
   - `lyco-shell` tetap **100% user-space** — dilarang menggunakan DLL injection, hook `dwm.exe`, maupun `SetWindowRgn` untuk custom corner radius.

---

## 4. Target Berikutnya (Milestone 5 Phase 2 — Menuju v1.0)

1. **Background Mode & File Logging:** Aktifkan `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` pada release build agar bebas console window, disertai rotasi/tulis log ke file (`%APPDATA%\lyco-shell\lyco-shell.log`).
2. **Single-Instance Guard:** Gunakan named mutex Win32 (`CreateMutexW`) saat startup agar hanya satu instance `lyco-shell` yang berjalan.
3. **System Tray Icon & Auto-Start Windows:** Pasang ikon tray native (`Shell_NotifyIconW`) untuk kontrol cepat + opsi toggle Auto-Start di `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
4. **Crash & Shutdown Recovery:** Perkuat `std::panic::set_hook` dan tangani `WM_QUERYENDSESSION` / `WM_ENDSESSION` agar `Shell_TrayWnd` selalu di-`SW_SHOW` kembali dan semua jendela staged di-restore dengan aman pada segala kondisi keluar/crash/shutdown.
