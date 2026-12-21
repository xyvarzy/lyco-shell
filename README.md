# Lyco Shell

Lightweight native Windows desktop shell written in Rust (`Win32`, `Direct3D 11`, `Direct2D`, `DirectComposition`) with a companion settings app built in Tauri v2.

## Features (v1.0.0)

- **Floating Dock** with live DWM window previews on hover, application grouping, and switchable dock themes
- **Overview / Task View** with keyboard navigation, live window search, and zero-blink permanent overlay surface
- **Stage Manager Mode** and native Windows Taskbar toggling
- **Shared GPU Context** (`D3D11` / `D2D1` / `DComp`) keeping memory usage lean (~44 MB at startup, ~60 MB after Overview)
- **System Tray** controls and **Lyco Settings** companion UI

## Requirements

- Windows 10 / Windows 11 (64-bit)
- **Microsoft Edge WebView2 Runtime** (pre-installed on Windows 11; required for `lyco-settings`)

## Installation

1. Download `lyco-shell-setup-v1.0.0.exe` from the Releases page.
2. Run the installer. Because the installer is self-signed, Windows SmartScreen will show **"Windows protected your PC"** — click **More info → Run anyway**.
3. Follow the wizard (keep **Start Lyco Shell automatically at Windows logon** checked for autostart).

### Why does the installer require Administrator privileges & install a certificate?

`lyco-shell.exe` uses the Windows `uiAccess="true"` manifest so the Dock and Overview can render cleanly above elevated (Administrator) windows. Windows requires any `uiAccess="true"` binary to:
1. Be installed in a trusted system directory (`C:\Program Files\lyco-shell\`).
2. Be signed by a certificate trusted in `LocalMachine\Root`.

The installer imports only the **public** certificate (`lyco-shell.cer`) for this purpose. Uninstalling **Lyco Shell** from *Windows Settings → Installed apps* automatically stops the running app gracefully, removes the `LycoShell` logon Scheduled Task, and deletes the certificate from `LocalMachine\Root`.

## Default Shortcuts

### Global
| Shortcut | Action |
| :--- | :--- |
| `Win + Tab` *(or 3-finger touchpad swipe up)* | Toggle Overview |
| `Ctrl + Shift + Alt + O` | Toggle Overview |
| `Ctrl + Shift + Alt + Space` | Toggle Overlay |
| `Ctrl + Shift + Alt + S` | Toggle Stage Manager Mode |
| `Ctrl + Shift + Alt + D` | Cycle Dock Theme |
| `Ctrl + Shift + Alt + T` | Toggle Native Windows Taskbar |
| `Ctrl + Shift + Alt + Q` | Emergency Quit |

### While Overview Is Open
| Shortcut | Action |
| :--- | :--- |
| `Arrow Keys` | Navigate windows |
| `Enter` | Focus selected window |
| `Esc` / `Win` | Close Overview |
| `A–Z`, `0–9`, `Space`, `-`, `.`, `Backspace` | Live search filter |

## Building from Source

~~~powershell
# 1. Generate local self-signed UIAccess certificate (one-time, Run as Admin)
.\scripts\setup-cert.ps1

# 2. Build & deploy locally (Run as Admin)
.\scripts\deploy.ps1

# 3. Build standalone installer (requires Inno Setup 6)
.\scripts\build-installer.ps1 -Version 1.0.0
~~~
