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

## Integrations Setup Guide

<a id="google-calendar-ics"></a>
### Google Calendar ICS URL

Follow these steps to connect your Google Calendar (read-only) to the Notch Todo & Calendar tab:

1. Open [Google Calendar](https://calendar.google.com/) in your browser.
2. Click the **Settings** gear icon (top-right) and select **Settings**.
3. In the left sidebar under **Settings for my calendars**, click the calendar you want to sync.
4. Scroll down to **Integrate calendar** and locate **Secret address in iCal format** (ends with `basic.ics`).
5. Copy that URL, paste it into **Lyco Settings → General → Integrations → Google Calendar (.ics Feed)**, and click **Apply**.

> **Warning:** Treat your Secret iCal URL like a password — anyone with this link can view your calendar events. Never share it publicly or commit it to Git.

<a id="gemini-api-key"></a>
### Gemini API Key

Follow these steps to enable **Ask Gemini** and **Translate** inside the Notch:

1. Open [Google AI Studio — API Keys](https://aistudio.google.com/apikey) and sign in with your Google account.
2. Click **Create API key**.
3. Select an existing Google Cloud project (or create a new one) when prompted.
4. Copy the generated key (`AIzaSy...`), paste it into **Lyco Settings → General → Integrations → Gemini API Key**, and click **Apply**.

> **Warning:** Keep your API key private. `lyco-shell` stores it locally in `%APPDATA%\lyco-shell\config.toml` and only sends it directly to `generativelanguage.googleapis.com`. Never share your key publicly.
