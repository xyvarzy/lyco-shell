#Requires -RunAsAdministrator
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$CertSubject = 'CN=LycoShell Local UIAccess'
$DeployDir = 'C:\Program Files\lyco-shell'

$cert = Get-ChildItem -Path 'Cert:\CurrentUser\My' |
    Where-Object { $_.Subject -eq $CertSubject -and $_.HasPrivateKey } |
    Sort-Object NotAfter -Descending |
    Select-Object -First 1

if (-not $cert) {
    Write-Host "Creating self-signed code signing certificate '$CertSubject' (valid for 5 years)..."
    $cert = New-SelfSignedCertificate `
        -Type CodeSigningCert `
        -Subject $CertSubject `
        -FriendlyName 'LycoShell Local UIAccess' `
        -CertStoreLocation 'Cert:\CurrentUser\My' `
        -NotAfter (Get-Date).AddYears(5)
    Write-Host "Created certificate with thumbprint: $($cert.Thumbprint)"
} else {
    Write-Host "Found existing certificate '$CertSubject' (Thumbprint: $($cert.Thumbprint), Expires: $($cert.NotAfter))."
}

$tempCer = Join-Path $env:TEMP ("lyco-shell-uiaccess-{0}.cer" -f ([Guid]::NewGuid().ToString('N')))
try {
    Export-Certificate -Cert $cert -FilePath $tempCer | Out-Null

    Write-Host 'Importing certificate into Cert:\LocalMachine\Root...'
    Import-Certificate -FilePath $tempCer -CertStoreLocation 'Cert:\LocalMachine\Root' | Out-Null

    Write-Host 'Importing certificate into Cert:\LocalMachine\TrustedPublisher...'
    Import-Certificate -FilePath $tempCer -CertStoreLocation 'Cert:\LocalMachine\TrustedPublisher' | Out-Null
}
finally {
    if (Test-Path -LiteralPath $tempCer) {
        Remove-Item -LiteralPath $tempCer -Force -ErrorAction SilentlyContinue
    }
}

if (-not (Test-Path -LiteralPath $DeployDir)) {
    New-Item -ItemType Directory -Path $DeployDir -Force | Out-Null
    Write-Host "Created deployment directory: $DeployDir"
} else {
    Write-Host "Deployment directory already exists: $DeployDir"
}

Write-Host 'Setup complete. You can now run scripts\deploy.ps1 to build, sign, and launch lyco-shell.'
