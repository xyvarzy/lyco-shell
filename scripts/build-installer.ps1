param(
    [string]$Version = '1.0.0',
    [switch]$SkipSettings
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$CertSubject = 'CN=LycoShell Local UIAccess'
$ProjectRoot = Split-Path -Parent $PSScriptRoot
$DistDir = Join-Path $ProjectRoot 'dist'
$CerPath = Join-Path $DistDir 'lyco-shell.cer'
$ReleaseExe = Join-Path $ProjectRoot 'target\release\lyco-shell.exe'
$SettingsDir = Join-Path $ProjectRoot 'lyco-settings'
$SettingsReleaseExe = Join-Path $SettingsDir 'src-tauri\target\release\lyco-settings.exe'
$IssPath = Join-Path $ProjectRoot 'installer\lyco-shell.iss'

$isccCmd = Get-Command iscc -ErrorAction SilentlyContinue
$iscc = if ($isccCmd) { $isccCmd.Source } else { $null }
if (-not $iscc) {
    foreach ($c in @(
        (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'),
        'C:\Program Files (x86)\Inno Setup 6\ISCC.exe',
        'C:\Program Files\Inno Setup 6\ISCC.exe'
    )) {
        if (Test-Path -LiteralPath $c) { $iscc = $c; break }
    }
}
if (-not $iscc) {
    throw "ISCC.exe tidak ditemukan. Install dulu: winget install -e --id JRSoftware.InnoSetup"
}

$cert = Get-ChildItem -Path 'Cert:\CurrentUser\My' |
    Where-Object { $_.Subject -eq $CertSubject -and $_.HasPrivateKey } |
    Sort-Object NotAfter -Descending |
    Select-Object -First 1
if (-not $cert) {
    throw "Sertifikat '$CertSubject' tidak ditemukan di Cert:\CurrentUser\My."
}

Write-Host "Building lyco-shell release..." -ForegroundColor Cyan
Push-Location $ProjectRoot
try {
    & cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build --release gagal ($LASTEXITCODE)" }
} finally { Pop-Location }

if (-not $SkipSettings) {
    Write-Host "Building lyco-settings release..." -ForegroundColor Cyan
    Push-Location $SettingsDir
    try {
        & npm.cmd run tauri build '--' --no-bundle
        if ($LASTEXITCODE -ne 0) { throw "tauri build gagal ($LASTEXITCODE)" }
    } finally { Pop-Location }
}

if (-not (Test-Path -LiteralPath $ReleaseExe)) { throw "Tidak ditemukan: $ReleaseExe" }
if (-not (Test-Path -LiteralPath $SettingsReleaseExe)) { throw "Tidak ditemukan: $SettingsReleaseExe" }

Write-Host "Signing binaries ($($cert.Thumbprint))..." -ForegroundColor Cyan
foreach ($bin in @($ReleaseExe, $SettingsReleaseExe)) {
    $sig = Set-AuthenticodeSignature -FilePath $bin -Certificate $cert -HashAlgorithm SHA256
    if ($sig.Status -ne 'Valid') {
        throw "Gagal signing '$bin': $($sig.Status) - $($sig.StatusMessage)"
    }
}

New-Item -ItemType Directory -Path $DistDir -Force | Out-Null
Export-Certificate -Cert $cert -FilePath $CerPath -Type CERT -Force | Out-Null

Write-Host "Compiling installer with Inno Setup..." -ForegroundColor Cyan
& $iscc "/DMyAppVersion=$Version" "/DMyCertThumbprint=$($cert.Thumbprint)" $IssPath
if ($LASTEXITCODE -ne 0) { throw "ISCC.exe gagal ($LASTEXITCODE)" }

$SetupExe = Join-Path $DistDir "lyco-shell-setup-v$Version.exe"
$sigSetup = Set-AuthenticodeSignature -FilePath $SetupExe -Certificate $cert -HashAlgorithm SHA256
if ($sigSetup.Status -ne 'Valid') {
    Write-Warning "Signing setup.exe status: $($sigSetup.Status)"
}

Write-Host "`nSelesai! Installer siap di: $SetupExe" -ForegroundColor Green
