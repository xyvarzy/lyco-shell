#Requires -RunAsAdministrator
param(
    [switch]$SkipSettings
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$CertSubject = 'CN=LycoShell Local UIAccess'
$ProjectRoot = Split-Path -Parent $PSScriptRoot
$ReleaseExe = Join-Path $ProjectRoot 'target\release\lyco-shell.exe'
$SettingsDir = Join-Path $ProjectRoot 'lyco-settings'
$SettingsReleaseExe = Join-Path $SettingsDir 'src-tauri\target\release\lyco-settings.exe'
$DeployDir = 'C:\Program Files\lyco-shell'
$DeployExe = Join-Path $DeployDir 'lyco-shell.exe'
$DeploySettingsExe = Join-Path $DeployDir 'lyco-settings.exe'
$StartMenuProgramsDir = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'

function Stop-AppGracefully {
    param(
        [Parameter(Mandatory = $true)]
        [string]$ProcessName
    )

    $existingProcs = @(Get-Process -Name $ProcessName -ErrorAction SilentlyContinue)
    if ($existingProcs.Count -eq 0) {
        return
    }

    Write-Host "Stopping any running $ProcessName process gracefully..."
    foreach ($proc in $existingProcs) {
        try {
            $null = $proc.CloseMainWindow()
        }
        catch {
            # Ignore if process already exited or has no main window.
        }
    }

    $deadline = (Get-Date).AddSeconds(2)
    while ((Get-Date) -lt $deadline) {
        $stillRunning = @(Get-Process -Name $ProcessName -ErrorAction SilentlyContinue)
        if ($stillRunning.Count -eq 0) {
            break
        }
        Start-Sleep -Milliseconds 100
    }

    $remaining = @(Get-Process -Name $ProcessName -ErrorAction SilentlyContinue)
    if ($remaining.Count -gt 0) {
        Write-Host "$ProcessName did not exit within 2s; forcing stop..."
        Stop-Process -Name $ProcessName -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 200
    }
}

function Set-StartMenuShortcut {
    param(
        [Parameter(Mandatory = $true)]
        [string]$ShortcutPath,
        [Parameter(Mandatory = $true)]
        [string]$TargetPath,
        [Parameter(Mandatory = $true)]
        [string]$WorkingDirectory,
        [Parameter(Mandatory = $true)]
        [string]$Description
    )

    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut($ShortcutPath)
    $shortcut.TargetPath = $TargetPath
    $shortcut.WorkingDirectory = $WorkingDirectory
    $shortcut.IconLocation = "$TargetPath,0"
    $shortcut.Description = $Description
    $shortcut.Save()
}

Stop-AppGracefully -ProcessName 'lyco-shell'

Write-Host "Building lyco-shell release binary in '$ProjectRoot'..."
Push-Location $ProjectRoot
try {
    & cargo build --release
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build --release failed with exit code $LASTEXITCODE"
    }
}
finally {
    Pop-Location
}

if (-not (Test-Path -LiteralPath $ReleaseExe)) {
    throw "Expected release binary not found at: $ReleaseExe"
}

$cert = Get-ChildItem -Path 'Cert:\CurrentUser\My' |
    Where-Object { $_.Subject -eq $CertSubject -and $_.HasPrivateKey } |
    Sort-Object NotAfter -Descending |
    Select-Object -First 1

if (-not $cert) {
    throw "Code signing certificate '$CertSubject' not found in Cert:\CurrentUser\My. Run scripts\setup-cert.ps1 first."
}

Write-Host "Signing '$ReleaseExe' with '$CertSubject' ($($cert.Thumbprint))..."
$sig = Set-AuthenticodeSignature -FilePath $ReleaseExe -Certificate $cert -HashAlgorithm SHA256
if ($sig.Status -ne 'Valid') {
    throw "Authenticode signature is not valid (Status: $($sig.Status), Message: $($sig.StatusMessage))."
}

if (-not (Test-Path -LiteralPath $DeployDir)) {
    New-Item -ItemType Directory -Path $DeployDir -Force | Out-Null
}

Write-Host "Copying signed lyco-shell binary to '$DeployExe'..."
Copy-Item -LiteralPath $ReleaseExe -Destination $DeployExe -Force

if (-not $SkipSettings) {
    Write-Host "Building lyco-settings release binary (embedded frontend assets) in '$SettingsDir'..."
    Push-Location $SettingsDir
    try {
        & npm.cmd run tauri build '--' --no-bundle
        if ($LASTEXITCODE -ne 0) {
            throw "npm.cmd run tauri build -- --no-bundle failed with exit code $LASTEXITCODE"
        }
    }
    finally {
        Pop-Location
    }

    if (-not (Test-Path -LiteralPath $SettingsReleaseExe)) {
        throw "Expected lyco-settings release binary not found at: $SettingsReleaseExe"
    }

    Stop-AppGracefully -ProcessName 'lyco-settings'

    Write-Host "Copying lyco-settings binary to '$DeploySettingsExe'..."
    Copy-Item -LiteralPath $SettingsReleaseExe -Destination $DeploySettingsExe -Force
}
else {
    Write-Host 'Skipping lyco-settings build and copy (-SkipSettings).'
}

if (-not (Test-Path -LiteralPath $StartMenuProgramsDir)) {
    New-Item -ItemType Directory -Path $StartMenuProgramsDir -Force | Out-Null
}

$shellShortcutPath = Join-Path $StartMenuProgramsDir 'lyco-shell.lnk'
Write-Host "Updating Start Menu shortcut '$shellShortcutPath'..."
Set-StartMenuShortcut `
    -ShortcutPath $shellShortcutPath `
    -TargetPath $DeployExe `
    -WorkingDirectory $DeployDir `
    -Description 'lyco-shell Desktop Shell'

if (Test-Path -LiteralPath $DeploySettingsExe) {
    $settingsShortcutPath = Join-Path $StartMenuProgramsDir 'lyco-settings.lnk'
    Write-Host "Updating Start Menu shortcut '$settingsShortcutPath'..."
    Set-StartMenuShortcut `
        -ShortcutPath $settingsShortcutPath `
        -TargetPath $DeploySettingsExe `
        -WorkingDirectory $DeployDir `
        -Description 'lyco-shell Settings'
}

Write-Host 'Launching lyco-shell via explorer.exe (non-Admin user token + uiAccess="true")...'
Start-Process explorer.exe -ArgumentList ('"{0}"' -f $DeployExe)

Write-Host 'Deploy complete.'
