import type { AppLanguage, LycoPalette, SegmentId } from "./types";

export interface LocalizedStrings {
  app: {
    title: string;
    minimize: string;
    close: string;
    navAria: string;
    sectionsAriaSuffix: string;
    liveStatus: string;
    savingStatus: string;
    syncErrorStatus: string;
    refreshTitle: string;
    unsavedBanner: (segmentLabel: string) => string;
    cancel: string;
    apply: string;
    applying: string;
    dotShellRunning: string;
    dotShellStopped: string;
    dotShellMissing: string;
    dotNotchActive: string;
    dotNotchWaiting: string;
    dotNotchDisabled: string;
  };
  nav: Record<
    SegmentId,
    {
      label: string;
      description: string;
      sections: Record<string, string>;
    }
  >;
  status: {
    notInstalled: string;
    running: string;
    stopped: string;
    active: string;
    enabledStopped: string;
    disabled: string;
    configured: string;
    notConfigured: string;
    loaded: string;
    defaults: string;
  };
  themes: {
    pitch: string;
    dark: string;
    light: string;
  };
  paletteNames: Record<LycoPalette, string>;
  general: {
    title: string;
    subtitle: string;
    notDetectedTitle: string;
    notDetectedBody: string;
    enableShell: string;
    enableShellDesc: string;
    reloadShell: string;
    reloadShellDesc: string;
    reloadPending: string;
    enableShellMissing: string;
    enableShellStopping: string;
    enableShellStarting: string;
    startWithWindows: string;
    startWithWindowsDesc: string;
    language: string;
    languageDesc: string;
    theme: string;
    themeDesc: string;
    themeAria: string;
    privacyTitle: string;
    privacyBody: string;
    geminiTitle: string;
    geminiGetKey: string;
    geminiHelp: string;
    readmeGuidePrefix: string;
    readmeGuideLink: string;
    calendarTitle: string;
    calendarInvalid: string;
    calendarHelp: string;
    show: string;
    hide: string;
    showApiKey: string;
    hideApiKey: string;
    showCalendarUrl: string;
    hideCalendarUrl: string;
    save: string;
    clear: string;
    hotkeysIntro: string;
    hotkeyScopes: {
      global: string;
      expanded: string;
      shell: string;
    };
    hotkeyActions: string[];
    activeConfig: string;
    openConfigFolder: string;
    reload: string;
    reloadAria: string;
    pinSync: string;
    pinSyncDesc: (manualPins: number, hiddenCount: number) => string;
    restorePins: string;
    resetDefaults: string;
    resetDefaultsDesc: string;
    confirmReset: string;
  };
  shell: {
    title: string;
    subtitle: string;
    notDetectedBody: string;
    enableDock: string;
    enableDockDesc: string;
    dockVisibility: string;
    dockVisibilityAria: string;
    visibilityModes: {
      always_show: { label: string; summary: string };
      smart_hide: { label: string; summary: string };
      auto_hide: { label: string; summary: string };
    };
    dockTheme: string;
    dockThemeDesc: string;
    dockThemeAria: string;
    dockThemes: {
      dark: { label: string; summary: string };
      light: { label: string; summary: string };
      acrylic: { label: string; summary: string };
      translucent: { label: string; summary: string };
    };
    magnification: string;
    magnificationDesc: string;
    magnificationAria: string;
    dockSize: string;
    dockSizeDesc: string;
    dockSizeAria: string;
    dockSizes: {
      small: string;
      medium: string;
      large: string;
    };
    switcherFade: string;
    switcherFadeDesc: string;
    stagingTitle: string;
    stagingDescPrefix: string;
    stagingDescSuffix: string;
  };
  notch: {
    title: string;
    subtitle: string;
    enableNotch: string;
    enableNotchDesc: string;
    reloadNotch: string;
    reloadNotchDesc: string;
    reloadPending: string;
    floatingPill: string;
    floatingPillDesc: string;
    shrinkMaximized: string;
    shrinkMaximizedDesc: string;
    autoHideFs: string;
    autoHideFsDesc: string;
    allowHoverFs: string;
    allowHoverFsDesc: string;
    showPeekBarFs: string;
    showPeekBarFsDesc: string;
    expandOnHover: string;
    expandOnHoverDesc: string;
    autoCollapseDelay: string;
    autoCollapseDelayDesc: string;
    autoCollapseAria: string;
    instant: string;
    shortcutAutoClose: string;
    shortcutAutoClosePrefix: string;
    shortcutAutoCloseAria: string;
    autoClose5s: string;
    escOnly: string;
    waPrivacy: string;
    waPrivacyDesc: string;
    waPrivacyAria: string;
    waCountOnly: string;
    waSenderOnly: string;
    waFull: string;
    batteryAlerts: string;
    batteryAlertsDesc: string;
    notchTheme: string;
    notchThemeDesc: string;
    notchThemeAria: string;
    lycoPalette: string;
    lycoPaletteDesc: string;
    lycoPaletteAria: string;
    notchLanguage: string;
    notchLanguageDesc: string;
    notchLanguageAria: string;
    notchLangEn: string;
    notchLangId: string;
    homeNickname: string;
    homeNicknameDesc: string;
    homeNicknamePlaceholder: string;
    monitorMode: string;
    monitorModeAria: string;
    monitorModePrimaryFollowHover: string;
    monitorModePrimaryFollowHoverDesc: string;
    monitorModeAll: string;
    monitorModeAllDesc: string;
    lycoduckMode: string;
    lycoduckModeDesc: string;
    lycoduckModeAria: string;
    homeAnimationEnabled: string;
    homeAnimationEnabledDesc: string;
    lycoduckAuto: string;
    lycoduckWakeUp: string;
    lycoduckProductive: string;
    lycoduckSleep: string;
    borderRim: string;
    borderRimDesc: string;
    batteryDisplay: string;
    batteryDisplayDesc: string;
    batteryDisplayAria: string;
    batteryIcon: string;
    batteryPercent: string;
    batteryBoth: string;
    batteryNone: string;
    idleDateFormat: string;
    idleDateFormatDesc: string;
    idleDateFormatAria: string;
    idleDateNone: string;
  };
}

const EN: LocalizedStrings = {
  app: {
    title: "lyco-shell Settings",
    minimize: "Minimize window",
    close: "Close window",
    navAria: "Settings pages",
    sectionsAriaSuffix: "sections",
    liveStatus: "Live · config.toml",
    savingStatus: "Saving…",
    syncErrorStatus: "Sync error",
    refreshTitle: "Refresh status",
    unsavedBanner: (segmentLabel) => `You have unsaved ${segmentLabel} changes.`,
    cancel: "Cancel",
    apply: "Apply",
    applying: "Applying…",
    dotShellRunning: "lyco-shell is running",
    dotShellStopped: "lyco-shell is stopped",
    dotShellMissing: "lyco-shell not installed",
    dotNotchActive: "Notch is active",
    dotNotchWaiting: "Notch is enabled (waiting for lyco-shell)",
    dotNotchDisabled: "Notch is disabled",
  },
  nav: {
    general: {
      label: "General",
      description: "Startup, language, theme, integrations, and shortcuts.",
      sections: {
        "general-runtime": "Runtime & Startup",
        "general-appearance": "Appearance",
        "general-integrations": "Integrations",
        "general-hotkeys": "Hotkeys",
        "general-system": "Config & System",
      },
    },
    shell: {
      label: "Shell",
      description: "Dock, Alt+Tab switcher, and window staging.",
      sections: {
        "shell-dock": "Dock",
        "shell-switcher": "App Switcher",
        "shell-stage-manager": "Stage Manager",
      },
    },
    notch: {
      label: "Notch",
      description: "Top capsule visibility, interaction, notifications, and look.",
      sections: {
        "notch-visibility": "Visibility & Fullscreen",
        "notch-behavior": "Interaction",
        "notch-notifications": "Notifications",
        "notch-display": "Display & Surface",
      },
    },
  },
  status: {
    notInstalled: "Not Installed",
    running: "Running",
    stopped: "Stopped",
    active: "Active",
    enabledStopped: "Enabled (Shell Stopped)",
    disabled: "Disabled",
    configured: "Configured",
    notConfigured: "Not configured",
    loaded: "Loaded",
    defaults: "Defaults",
  },
  themes: {
    pitch: "Pitch Black",
    dark: "Dark",
    light: "Light",
  },
  paletteNames: {
    default: "Default",
    disable: "Disable",
    merah: "Red",
    kuning: "Yellow",
    hijau: "Green",
    biru: "Blue",
    ungu: "Purple",
    pink: "Pink",
    orange: "Orange",
  },
  general: {
    title: "General",
    subtitle: "Startup, language, appearance, integrations, and shortcuts.",
    notDetectedTitle: "lyco-shell.exe not found.",
    notDetectedBody: "Place it next to lyco-settings.exe or in C:\\Program Files\\lyco-shell\\ to enable controls.",
    enableShell: "Enable Shell",
    enableShellDesc: "Turns Dock and Notch on or off. Turning this off restores the Windows taskbar.",
    reloadShell: "Reload Shell",
    reloadShellDesc: "Perform a full restart of the Shell and Dock process cleanly.",
    reloadPending: "Pending Apply",
    enableShellMissing: "Install lyco-shell.exe first to start the shell.",
    enableShellStopping: "Closing lyco-shell and restoring the Windows taskbar…",
    enableShellStarting: "Starting lyco-shell.exe…",
    startWithWindows: "Start with Windows",
    startWithWindowsDesc: "Launch lyco-shell automatically when you sign in.",
    language: "Language",
    languageDesc: "Changes the language of this settings window immediately.",
    theme: "Theme",
    themeDesc: "Applies only to this settings window. Notch and Dock keep their own themes.",
    themeAria: "Settings Theme",
    privacyTitle: "Private & Local Only",
    privacyBody: "Your API key and calendar URL stay on this PC (config.toml) and connect directly to Google.",
    geminiTitle: "Google Gemini (Ask Gemini)",
    geminiGetKey: "Get API Key",
    geminiHelp: "Create a free key in Google AI Studio (aistudio.google.com/apikey) and paste it here.",
    readmeGuidePrefix: "Not sure where to get this?",
    readmeGuideLink: "See the README guide.",
    calendarTitle: "Google Calendar (.ics Feed)",
    calendarInvalid: "URL must start with http:// or https:// and contain .ics.",
    calendarHelp: "In Google Calendar on web: Settings → choose calendar → Integrate calendar → copy 'Secret address in iCal format'.",
    show: "Show",
    hide: "Hide",
    showApiKey: "Show API key",
    hideApiKey: "Hide API key",
    showCalendarUrl: "Show calendar URL",
    hideCalendarUrl: "Hide calendar URL",
    save: "Save",
    clear: "Clear",
    hotkeysIntro: "Active shortcuts registered by lyco-shell.",
    hotkeyScopes: {
      global: "Global",
      expanded: "When Notch is open",
      shell: "Shell",
    },
    hotkeyActions: [
      "Open Spotlight",
      "Ask Gemini",
      "Toggle Notch",
      "Switch Notch Tabs",
      "Toggle App Switcher",
      "Toggle Window Overview",
      "Toggle Stage Manager",
      "Cycle Dock Theme",
      "Toggle Windows Taskbar",
      "Exit lyco-shell",
    ],
    activeConfig: "Active config.toml",
    openConfigFolder: "Open Config Folder",
    reload: "Reload",
    reloadAria: "Reload configuration and status",
    pinSync: "Taskbar Pin Sync",
    pinSyncDesc: (manualPins, hiddenCount) => {
      const pinWord = manualPins === 1 ? "pin" : "pins";
      return hiddenCount === 0
        ? `${manualPins} manual ${pinWord} · All Windows taskbar pins are synced.`
        : `${manualPins} manual ${pinWord} · ${hiddenCount} hidden from auto-sync.`;
    },
    restorePins: "Restore Pins",
    resetDefaults: "Reset to Defaults",
    resetDefaultsDesc: "Restore all Shell and Notch settings to factory defaults.",
    confirmReset: "Confirm Reset",
  },
  shell: {
    title: "Shell",
    subtitle: "Customize Dock, Alt+Tab switcher, and window staging.",
    notDetectedBody: "Place lyco-shell.exe next to lyco-settings.exe or in C:\\Program Files\\lyco-shell\\ to unlock Shell controls.",
    enableDock: "Enable Dock",
    enableDockDesc: "Replaces the Windows taskbar with the bottom Dock. Turning this off restores the Windows taskbar.",
    dockVisibility: "Dock Visibility",
    dockVisibilityAria: "Dock Visibility",
    visibilityModes: {
      always_show: {
        label: "Always Show",
        summary: "Stays visible and keeps maximized windows above the Dock.",
      },
      smart_hide: {
        label: "Smart Hide",
        summary: "Hides when a window is maximized or overlaps the Dock area.",
      },
      auto_hide: {
        label: "Auto-Hide",
        summary: "Stays hidden until your cursor touches the bottom edge.",
      },
    },
    dockTheme: "Dock Theme",
    dockThemeDesc: "Pick the background look for the bottom Dock.",
    dockThemeAria: "Dock Theme",
    dockThemes: {
      dark: {
        label: "Dark",
        summary: "Clean dark translucent surface with crisp light icons.",
      },
      light: {
        label: "Light",
        summary: "Bright frosted-light surface with dark accents.",
      },
      acrylic: {
        label: "Acrylic",
        summary: "Soft glass tint with a subtle edge highlight.",
      },
      translucent: {
        label: "Translucent",
        summary: "Clear background showing only icons and dots.",
      },
    },
    magnification: "Magnification",
    magnificationDesc: "Icon zoom on hover. Choose 0% to keep icons fixed.",
    magnificationAria: "Dock Magnification",
    dockSize: "Dock Size",
    dockSizeDesc: "Changes icon size and Dock height.",
    dockSizeAria: "Dock Size",
    dockSizes: {
      small: "Small",
      medium: "Medium",
      large: "Large",
    },
    switcherFade: "Switcher Background Fade",
    switcherFadeDesc: "Adds a soft dark fade behind the left Alt+Tab strip for better contrast.",
    stagingTitle: "Dual-Swap Window Staging",
    stagingDescPrefix: "Enable or toggle staging anytime with",
    stagingDescSuffix: "or the Dock right-click menu. Turning it off restores staged windows.",
  },
  notch: {
    title: "Notch",
    subtitle: "Interactive top capsule for media, tasks, timers, and Spotlight.",
    enableNotch: "Enable Notch",
    enableNotchDesc: "Show the top-center capsule for media, timers, notes, clipboard, and Spotlight.",
    reloadNotch: "Reload Notch",
    reloadNotchDesc: "Refresh Notch configuration, theme, and integrations without restarting Shell.",
    reloadPending: "Pending Apply",
    floatingPill: "Floating Pill",
    floatingPillDesc: "Show the Notch as a rounded floating pill instead of flush to the top edge.",
    shrinkMaximized: "Shrink on Maximized Windows",
    shrinkMaximizedDesc: "Collapse to a thin bar at the top when a window is maximized.",
    autoHideFs: "Auto-hide in Fullscreen",
    autoHideFsDesc: "Automatically hide the Notch during fullscreen games, videos, or presentations.",
    allowHoverFs: "Allow Hover on Fullscreen",
    allowHoverFsDesc: "Move your cursor to the top center to reveal the Notch in fullscreen. Turn off while gaming.",
    showPeekBarFs: "Show Peek Bar on Fullscreen",
    showPeekBarFsDesc: "Show a thin line at the top center as a hover hint (requires Allow Hover above).",
    expandOnHover: "Expand on Hover",
    expandOnHoverDesc: "Open the Notch when resting your cursor on it. Turn off to open on click.",
    autoCollapseDelay: "Auto-collapse Delay",
    autoCollapseDelayDesc: "Wait time before closing after your cursor leaves.",
    autoCollapseAria: "Auto-collapse Delay",
    instant: "Instant",
    shortcutAutoClose: "Shortcut Auto-close",
    shortcutAutoClosePrefix: "Behavior when opened with",
    shortcutAutoCloseAria: "Shortcut Auto-close",
    autoClose5s: "Auto-close 5s",
    escOnly: "Esc Only",
    waPrivacy: "WhatsApp Toast Privacy",
    waPrivacyDesc: "Choose how much detail appears on incoming WhatsApp alerts.",
    waPrivacyAria: "WhatsApp Toast Privacy",
    waCountOnly: "Count Only",
    waSenderOnly: "Sender",
    waFull: "Full",
    batteryAlerts: "Battery Alerts",
    batteryAlertsDesc: "Show alerts when charging, unplugged, or low on battery.",
    notchTheme: "Notch Theme",
    notchThemeDesc: "Sets the Notch and Spotlight look separately from Settings and Dock.",
    notchThemeAria: "Notch Theme",
    lycoPalette: "Lyco Palette",
    lycoPaletteDesc: "Accent glow color for expanded Notch tabs. Gemini, Translate, and alerts keep their own colors.",
    lycoPaletteAria: "Lyco Palette",
    notchLanguage: "Notch Language",
    notchLanguageDesc: "Language used on the Notch Home page (independent from General Settings).",
    notchLanguageAria: "Notch Language",
    notchLangEn: "English",
    notchLangId: "Bahasa Indonesia",
    homeNickname: "Home Nickname",
    homeNicknameDesc: "Optional name shown in the Home greeting (max 10 characters).",
    homeNicknamePlaceholder: "Optional (max 10 chars)",
    monitorMode: "Monitor",
    monitorModeAria: "Notch monitor mode",
    monitorModePrimaryFollowHover: "Primary + follow hover",
    monitorModePrimaryFollowHoverDesc:
      "Shows on the primary monitor and moves to a secondary monitor when the cursor hovers its top edge, unless you are typing in the notch.",
    monitorModeAll: "All monitors",
    monitorModeAllDesc: "Shows a notch on every detected monitor.",
    lycoduckMode: "Lycoduck Mode",
    lycoduckModeDesc: "Choose automatic time-based animation or preview a specific Home mood.",
    lycoduckModeAria: "Lycoduck Mode",
    homeAnimationEnabled: "Home Lycoduck Animation",
    homeAnimationEnabledDesc: "Turn off to use the lightweight static icon and reduce memory usage.",
    lycoduckAuto: "Auto (By Time)",
    lycoduckWakeUp: "Wake Up",
    lycoduckProductive: "Productive",
    lycoduckSleep: "Sleep",
    borderRim: "Subtle Border Rim",
    borderRimDesc: "Draw a thin hairline around the Notch so it stands out on dark titlebars.",
    batteryDisplay: "Battery Display",
    batteryDisplayDesc: "How battery status appears on the idle Notch.",
    batteryDisplayAria: "Battery Display",
    batteryIcon: "Icon",
    batteryPercent: "Percent",
    batteryBoth: "Both",
    batteryNone: "None",
    idleDateFormat: "Idle Date Format",
    idleDateFormatDesc: "Short date shown on the left side of the idle Notch.",
    idleDateFormatAria: "Idle Date Format",
    idleDateNone: "None",
  },
};

const ID: LocalizedStrings = {
  app: {
    title: "Pengaturan lyco-shell",
    minimize: "Perkecil jendela",
    close: "Tutup jendela",
    navAria: "Halaman pengaturan",
    sectionsAriaSuffix: "bagian",
    liveStatus: "Aktif · config.toml",
    savingStatus: "Menyimpan…",
    syncErrorStatus: "Gagal sinkron",
    refreshTitle: "Segarkan status",
    unsavedBanner: (segmentLabel) => `Ada perubahan ${segmentLabel} yang belum disimpan.`,
    cancel: "Batal",
    apply: "Terapkan",
    applying: "Menerapkan…",
    dotShellRunning: "lyco-shell sedang berjalan",
    dotShellStopped: "lyco-shell sedang berhenti",
    dotShellMissing: "lyco-shell belum terpasang",
    dotNotchActive: "Notch aktif",
    dotNotchWaiting: "Notch aktif (menunggu lyco-shell)",
    dotNotchDisabled: "Notch dimatikan",
  },
  nav: {
    general: {
      label: "Umum",
      description: "Startup, bahasa, tema, integrasi, dan pintasan.",
      sections: {
        "general-runtime": "Aplikasi & Startup",
        "general-appearance": "Tampilan",
        "general-integrations": "Integrasi",
        "general-hotkeys": "Pintasan Keyboard",
        "general-system": "Konfigurasi & Sistem",
      },
    },
    shell: {
      label: "Shell",
      description: "Dock, pengalih Alt+Tab, dan staging jendela.",
      sections: {
        "shell-dock": "Dock",
        "shell-switcher": "Pengalih Aplikasi",
        "shell-stage-manager": "Stage Manager",
      },
    },
    notch: {
      label: "Notch",
      description: "Tampilan, interaksi, notifikasi, dan layar penuh Notch.",
      sections: {
        "notch-visibility": "Tampilan & Fullscreen",
        "notch-behavior": "Interaksi",
        "notch-notifications": "Notifikasi",
        "notch-display": "Permukaan & Status",
      },
    },
  },
  status: {
    notInstalled: "Belum Terpasang",
    running: "Berjalan",
    stopped: "Berhenti",
    active: "Aktif",
    enabledStopped: "Aktif (Shell Berhenti)",
    disabled: "Mati",
    configured: "Terpasang",
    notConfigured: "Belum diatur",
    loaded: "Termuat",
    defaults: "Bawaan",
  },
  themes: {
    pitch: "Hitam Pekat",
    dark: "Gelap",
    light: "Terang",
  },
  paletteNames: {
    default: "Bawaan",
    disable: "Nonaktif",
    merah: "Merah",
    kuning: "Kuning",
    hijau: "Hijau",
    biru: "Biru",
    ungu: "Ungu",
    pink: "Pink",
    orange: "Oranye",
  },
  general: {
    title: "Umum",
    subtitle: "Startup, bahasa, tampilan, integrasi, dan pintasan.",
    notDetectedTitle: "lyco-shell.exe tidak ditemukan.",
    notDetectedBody: "Letakkan di samping lyco-settings.exe atau di C:\\Program Files\\lyco-shell\\ agar kontrol aktif.",
    enableShell: "Aktifkan Shell",
    enableShellDesc: "Menyalakan atau mematikan Dock dan Notch. Saat dimatikan, taskbar Windows kembali tampil.",
    reloadShell: "Muat Ulang Shell",
    reloadShellDesc: "Lakukan restart penuh proses Shell dan Dock secara bersih.",
    reloadPending: "Menunggu Terapkan",
    enableShellMissing: "Pasang lyco-shell.exe terlebih dahulu untuk menjalankan shell.",
    enableShellStopping: "Menutup lyco-shell dan mengembalikan taskbar Windows…",
    enableShellStarting: "Menjalankan lyco-shell.exe…",
    startWithWindows: "Jalan saat Windows Nyala",
    startWithWindowsDesc: "Jalankan lyco-shell otomatis setiap kali Anda masuk ke Windows.",
    language: "Bahasa",
    languageDesc: "Mengubah bahasa jendela pengaturan ini secara langsung.",
    theme: "Tema",
    themeDesc: "Hanya berlaku untuk jendela pengaturan ini. Notch dan Dock punya tema sendiri.",
    themeAria: "Tema Pengaturan",
    privacyTitle: "Privat & Lokal Saja",
    privacyBody: "Kunci API dan alamat kalender disimpan di PC ini (config.toml) dan dikirim langsung ke Google.",
    geminiTitle: "Google Gemini (Ask Gemini)",
    geminiGetKey: "Ambil Kunci API",
    geminiHelp: "Buat kunci gratis di Google AI Studio (aistudio.google.com/apikey), lalu tempel di sini.",
    readmeGuidePrefix: "Bingung cara mendapatkannya?",
    readmeGuideLink: "Lihat panduan di README.",
    calendarTitle: "Google Calendar (Feed .ics)",
    calendarInvalid: "Alamat harus diawali http:// atau https:// dan mengandung .ics.",
    calendarHelp: "Buka Google Calendar di web → Setelan → pilih kalender → Integrasikan kalender → salin 'Secret address in iCal format'.",
    show: "Tampilkan",
    hide: "Sembunyikan",
    showApiKey: "Tampilkan kunci API",
    hideApiKey: "Sembunyikan kunci API",
    showCalendarUrl: "Tampilkan alamat kalender",
    hideCalendarUrl: "Sembunyikan alamat kalender",
    save: "Simpan",
    clear: "Hapus",
    hotkeysIntro: "Pintasan keyboard aktif yang didaftarkan oleh lyco-shell.",
    hotkeyScopes: {
      global: "Global",
      expanded: "Saat Notch terbuka",
      shell: "Shell",
    },
    hotkeyActions: [
      "Buka Spotlight",
      "Tanya Gemini",
      "Buka / Tutup Notch",
      "Pindah Tab Notch",
      "Buka Pengalih Aplikasi",
      "Buka Ringkasan Jendela",
      "Aktifkan Stage Manager",
      "Ganti Tema Dock",
      "Tampilkan / Sembunyikan Taskbar Windows",
      "Keluar dari lyco-shell",
    ],
    activeConfig: "File config.toml Aktif",
    openConfigFolder: "Buka Folder Config",
    reload: "Muat Ulang",
    reloadAria: "Muat ulang konfigurasi dan status",
    pinSync: "Sinkron Pin Taskbar",
    pinSyncDesc: (manualPins, hiddenCount) =>
      hiddenCount === 0
        ? `${manualPins} pin manual · Semua pintasan taskbar Windows tersinkron.`
        : `${manualPins} pin manual · ${hiddenCount} disembunyikan dari sinkron otomatis.`,
    restorePins: "Pulihkan Pin",
    resetDefaults: "Kembalikan ke Bawaan",
    resetDefaultsDesc: "Kembalikan seluruh pengaturan Shell dan Notch ke nilai awal.",
    confirmReset: "Ya, Kembalikan",
  },
  shell: {
    title: "Shell",
    subtitle: "Atur Dock, pengalih Alt+Tab, dan staging jendela.",
    notDetectedBody: "Letakkan lyco-shell.exe di samping lyco-settings.exe atau di C:\\Program Files\\lyco-shell\\ untuk membuka kontrol Shell.",
    enableDock: "Aktifkan Dock",
    enableDockDesc: "Mengganti taskbar Windows dengan Dock di bawah layar. Saat dimatikan, taskbar Windows kembali tampil.",
    dockVisibility: "Mode Tampil Dock",
    dockVisibilityAria: "Mode Tampil Dock",
    visibilityModes: {
      always_show: {
        label: "Selalu Tampil",
        summary: "Dock selalu terlihat dan menjaga jendela maksimal berhenti di atasnya.",
      },
      smart_hide: {
        label: "Sembunyi Pintar",
        summary: "Bersembunyi otomatis saat ada jendela maksimal atau menutupi area Dock.",
      },
      auto_hide: {
        label: "Sembunyi Otomatis",
        summary: "Selalu tersembunyi sampai kursor menyentuh tepi bawah layar.",
      },
    },
    dockTheme: "Tema Dock",
    dockThemeDesc: "Pilih tampilan latar belakang untuk Dock di bawah layar.",
    dockThemeAria: "Tema Dock",
    dockThemes: {
      dark: {
        label: "Gelap",
        summary: "Latar gelap transparan dengan ikon terang yang tajam.",
      },
      light: {
        label: "Terang",
        summary: "Latar terang bersih dengan aksen gelap.",
      },
      acrylic: {
        label: "Akrilik",
        summary: "Kaca buram lembut dengan garis tepi tipis.",
      },
      translucent: {
        label: "Bening",
        summary: "Latar bening yang hanya menampilkan ikon dan titik aktif.",
      },
    },
    magnification: "Pembesaran Ikon",
    magnificationDesc: "Seberapa besar ikon membesar saat disentuh kursor. Pilih 0% agar tetap.",
    magnificationAria: "Pembesaran Ikon Dock",
    dockSize: "Ukuran Dock",
    dockSizeDesc: "Mengubah ukuran ikon dan tinggi Dock.",
    dockSizeAria: "Ukuran Dock",
    dockSizes: {
      small: "Kecil",
      medium: "Sedang",
      large: "Besar",
    },
    switcherFade: "Latar Gelap Pengalih Aplikasi",
    switcherFadeDesc: "Tambahkan bayangan gelap tipis di belakang daftar Alt+Tab kiri agar lebih jelas.",
    stagingTitle: "Staging Jendela (Dual-Swap)",
    stagingDescPrefix: "Nyalakan atau matikan kapan saja dengan",
    stagingDescSuffix: "atau menu klik kanan Dock. Saat dimatikan, semua jendela kembali normal.",
  },
  notch: {
    title: "Notch",
    subtitle: "Kapsul atas layar untuk media, tugas, timer, dan Spotlight.",
    enableNotch: "Aktifkan Notch",
    enableNotchDesc: "Tampilkan kapsul di tengah atas layar untuk media, timer, catatan, clipboard, dan Spotlight.",
    reloadNotch: "Muat Ulang Notch",
    reloadNotchDesc: "Segarkan konfigurasi, tema, dan integrasi Notch tanpa memulai ulang Shell.",
    reloadPending: "Menunggu Terapkan",
    floatingPill: "Pil Mengambang",
    floatingPillDesc: "Tampilkan Notch sedikit mengambang dengan sudut bulat, bukan menempel di tepi atas.",
    shrinkMaximized: "Perkecil saat Jendela Maksimal",
    shrinkMaximizedDesc: "Lipat Notch menjadi garis tipis di atas ketika ada jendela maksimal.",
    autoHideFs: "Sembunyikan saat Fullscreen",
    autoHideFsDesc: "Sembunyikan Notch otomatis ketika ada game, video, atau presentasi layar penuh.",
    allowHoverFs: "Tetap Bisa Dipanggil saat Fullscreen",
    allowHoverFsDesc: "Arahkan kursor ke tengah atas layar untuk memunculkan Notch meski sedang fullscreen. Matikan agar tidak mengganggu saat main game.",
    showPeekBarFs: "Tampilkan Garis Penanda",
    showPeekBarFsDesc: "Munculkan garis tipis di tengah atas layar sebagai penanda posisi hover (butuh opsi hover di atas aktif).",
    expandOnHover: "Buka saat Diarahkan Kursor",
    expandOnHoverDesc: "Buka Notch otomatis saat kursor diam di atasnya. Matikan untuk membuka dengan klik.",
    autoCollapseDelay: "Jeda Tutup Otomatis",
    autoCollapseDelayDesc: "Waktu tunggu sebelum Notch menutup setelah kursor menjauh.",
    autoCollapseAria: "Jeda Tutup Otomatis",
    instant: "Langsung",
    shortcutAutoClose: "Tutup Otomatis Pintasan",
    shortcutAutoClosePrefix: "Perilaku saat Notch dibuka dengan",
    shortcutAutoCloseAria: "Tutup Otomatis Pintasan",
    autoClose5s: "Tutup 5 detik",
    escOnly: "Esc Saja",
    waPrivacy: "Privasi Notifikasi WhatsApp",
    waPrivacyDesc: "Atur seberapa banyak isi pesan WhatsApp yang tampil di Notch.",
    waPrivacyAria: "Privasi Notifikasi WhatsApp",
    waCountOnly: "Jumlah Saja",
    waSenderOnly: "Pengirim",
    waFull: "Lengkap",
    batteryAlerts: "Peringatan Baterai",
    batteryAlertsDesc: "Tampilkan pemberitahuan saat mengisi daya, dicabut, atau baterai lemah.",
    notchTheme: "Tema Notch",
    notchThemeDesc: "Atur tampilan Notch dan Spotlight secara terpisah dari Pengaturan dan Dock.",
    notchThemeAria: "Tema Notch",
    lycoPalette: "Palet Warna Lyco",
    lycoPaletteDesc: "Warna cahaya latar untuk tab Notch. Gemini, Terjemahan, dan notifikasi tetap memakai warna khususnya.",
    lycoPaletteAria: "Palet Warna Lyco",
    notchLanguage: "Bahasa Notch",
    notchLanguageDesc: "Bahasa yang digunakan di halaman Home Notch (terpisah dari Pengaturan Umum).",
    notchLanguageAria: "Bahasa Notch",
    notchLangEn: "English",
    notchLangId: "Bahasa Indonesia",
    homeNickname: "Nama Panggilan Home",
    homeNicknameDesc: "Nama opsional yang tampil di sapaan Home (maks. 10 karakter).",
    homeNicknamePlaceholder: "Opsional (maks. 10 karakter)",
    monitorMode: "Monitor",
    monitorModeAria: "Mode monitor notch",
    monitorModePrimaryFollowHover: "Utama + ikuti hover",
    monitorModePrimaryFollowHoverDesc:
      "Tampil di monitor utama dan berpindah ke monitor sekunder saat kursor berada di tepi atasnya, kecuali saat kamu sedang mengetik di notch.",
    monitorModeAll: "Semua monitor",
    monitorModeAllDesc: "Menampilkan notch di setiap monitor yang terdeteksi.",
    lycoduckMode: "Mode Lycoduck",
    lycoduckModeDesc: "Pilih animasi otomatis sesuai waktu atau pratinjau suasana Home tertentu.",
    lycoduckModeAria: "Mode Lycoduck",
    homeAnimationEnabled: "Animasi Lycoduck Home",
    homeAnimationEnabledDesc: "Nonaktifkan untuk menggunakan ikon statis dan mengurangi penggunaan memori.",
    lycoduckAuto: "Otomatis (Sesuai Waktu)",
    lycoduckWakeUp: "Bangun",
    lycoduckProductive: "Produktif",
    lycoduckSleep: "Tidur",
    borderRim: "Garis Tepi Tipis",
    borderRimDesc: "Tampilkan garis halus di sekeliling Notch agar jelas di atas bilah judul gelap.",
    batteryDisplay: "Tampilan Baterai",
    batteryDisplayDesc: "Format status baterai yang muncul saat Notch tertutup.",
    batteryDisplayAria: "Tampilan Baterai",
    batteryIcon: "Ikon",
    batteryPercent: "Persen",
    batteryBoth: "Keduanya",
    batteryNone: "Nonaktif",
    idleDateFormat: "Format Tanggal Ringkas",
    idleDateFormatDesc: "Format tanggal pendek di sisi kiri Notch saat tertutup.",
    idleDateFormatAria: "Format Tanggal Ringkas",
    idleDateNone: "Nonaktif",
  },
};

export function getStrings(lang: AppLanguage | undefined): LocalizedStrings {
  return lang === "id" ? ID : EN;
}
