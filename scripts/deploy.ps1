#Requires -RunAsAdministrator
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$CertSubject = 'CN=LycoShell Local UIAccess'
$ProjectRoot = Split-Path -Parent $PSScriptRoot
$ReleaseExe = Join-Path $ProjectRoot 'target\release\lyco-shell.exe'
$DeployDir = 'C:\Program Files\lyco-shell'
$DeployExe = Join-Path $DeployDir 'lyco-shell.exe'

Write-Host 'Stopping any running lyco-shell process gracefully...'
$existingProcs = @(Get-Process -Name 'lyco-shell' -ErrorAction SilentlyContinue)
if ($existingProcs.Count -gt 0) {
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
        $stillRunning = @(Get-Process -Name 'lyco-shell' -ErrorAction SilentlyContinue)
        if ($stillRunning.Count -eq 0) {
            break
        }
        Start-Sleep -Milliseconds 100
    }

    $remaining = @(Get-Process -Name 'lyco-shell' -ErrorAction SilentlyContinue)
    if ($remaining.Count -gt 0) {
        Write-Host 'lyco-shell did not exit within 2s; forcing stop...'
        Stop-Process -Name 'lyco-shell' -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 200
    }
}

Write-Host "Building release binary in '$ProjectRoot'..."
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

Write-Host "Copying signed binary to '$DeployExe'..."
Copy-Item -LiteralPath $ReleaseExe -Destination $DeployExe -Force

Write-Host 'Launching lyco-shell via explorer.exe (non-Admin user token + uiAccess="true")...'
Start-Process explorer.exe -ArgumentList ('"{0}"' -f $DeployExe)

Write-Host 'Deploy complete.'
