# Build db-tabula.msix — the Microsoft Store package for the desktop GUI.
#
#   pwsh scripts/windows-msix.ps1 [-Publisher "CN=..."] [-OutDir target\msix]
#                                 [-CertPath cert.pfx] [-CertPassword pw]
#
# Produces target\msix\db-tabula.msix. Signing is optional here: an unsigned
# package can be packed and inspected but not installed, which is the right
# split for CI (which validates the manifest) versus a release (which signs).
#
# The build is compiled with DB_TABULA_CHANNEL=msstore, which is what stops the
# Store copy from offering its own updates — Microsoft Store policy 10.8.4
# requires updates to come from the Store. That is not a flag to change: see
# apps/desktop/src/channel.rs.
#
# Requires the Windows SDK (makeappx.exe, and signtool.exe when signing).

[CmdletBinding()]
param(
    # Must equal the subject of the signing certificate and the publisher
    # reserved in Partner Center, or the package will not install.
    [string]$Publisher = "CN=ynaoak",
    [string]$OutDir = "target\msix",
    [string]$CertPath = "",
    [string]$CertPassword = ""
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

# MSIX versions are four parts and the Store assigns the revision field, so it
# is pinned to 0 here; Cargo's version supplies the first three.
$cargoVersion = (Select-String -Path "apps\desktop\Cargo.toml" -Pattern '^version = "(.*)"' |
    Select-Object -First 1).Matches[0].Groups[1].Value
$packageVersion = "$cargoVersion.0"

Write-Host "==> Building db-tabula-gui $cargoVersion (channel: msstore)"
$env:DB_TABULA_CHANNEL = "msstore"
cargo build --release -p db-tabula-gui
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

$layout = Join-Path $OutDir "layout"
if (Test-Path $layout) { Remove-Item -Recurse -Force $layout }
New-Item -ItemType Directory -Force -Path $layout | Out-Null

Write-Host "==> Staging the package layout"
Copy-Item "target\release\db-tabula-gui.exe" (Join-Path $layout "db-tabula-gui.exe")
Copy-Item "apps\desktop\windows\assets" (Join-Path $layout "assets") -Recurse

(Get-Content "apps\desktop\windows\AppxManifest.xml.in" -Raw).
    Replace("@VERSION@", $packageVersion).
    Replace("@PUBLISHER@", $Publisher) |
    Set-Content (Join-Path $layout "AppxManifest.xml") -Encoding UTF8

Write-Host "==> Packing"
$msix = Join-Path $OutDir "db-tabula.msix"
# /o overwrites a previous build; makeappx validates AppxManifest.xml against
# the package schema here, which is the check worth having in CI.
makeappx pack /d $layout /p $msix /o
if ($LASTEXITCODE -ne 0) { throw "makeappx failed" }

if ($CertPath) {
    Write-Host "==> Signing"
    signtool sign /fd SHA256 /a /f $CertPath /p $CertPassword $msix
    if ($LASTEXITCODE -ne 0) { throw "signtool failed" }
} else {
    Write-Host "    (unsigned — it can be inspected but not installed)"
}

Write-Host "==> Built $msix"
Write-Host "    version:   $packageVersion"
Write-Host "    publisher: $Publisher"
