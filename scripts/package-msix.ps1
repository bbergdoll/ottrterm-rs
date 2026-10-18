<#
.SYNOPSIS
  Packages target\release\ottrterm-rs.exe as an MSIX: target\msix\OttrTerm_<version>_x64.msix

.DESCRIPTION
  Run `cargo build --release` first. Needs the Windows 10/11 SDK (makeappx,
  makepri, signtool), which GitHub's windows-latest runners have.

  Windows only installs signed MSIX packages, and the certificate's subject
  must equal -Publisher. Signing, in order of preference:
    -CertificatePath / -CertificatePassword   a .pfx file
    MSIX_CERT_BASE64 / MSIX_CERT_PASSWORD     the same, as environment variables (CI)
    -DevCertificate                           make a self-signed test certificate
  With none of these the package is left unsigned (fine for Store upload,
  which re-signs it).

  -Store builds the package for Microsoft Store upload instead: the identity
  comes from packaging\windows\store-identity.json (copied from Partner
  Center), it is never signed, and it goes to target\msix\store\.

.EXAMPLE
  cargo build --release; ./scripts/package-msix.ps1 -DevCertificate
#>
[CmdletBinding()]
param(
    [string]$Publisher = 'CN=Brant Bergdoll',
    [string]$PublisherDisplayName = 'Brant Bergdoll',
    [string]$IdentityName = 'BrantBergdoll.OttrTerm',
    [string]$CertificatePath,
    [string]$CertificatePassword,
    [switch]$DevCertificate,
    [switch]$Store
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$root = Resolve-Path (Join-Path $PSScriptRoot '..')
$out = Join-Path $root 'target\msix'

if ($Store) {
    $identity = Get-Content (Join-Path $root 'packaging\windows\store-identity.json') -Raw | ConvertFrom-Json
    foreach ($field in 'IdentityName', 'Publisher', 'PublisherDisplayName') {
        if (-not $identity.$field) {
            throw "packaging\windows\store-identity.json has no $field yet. Copy it from Partner Center > Product identity."
        }
    }
    $IdentityName = $identity.IdentityName
    $Publisher = $identity.Publisher
    $PublisherDisplayName = $identity.PublisherDisplayName
    # The Store signs packages itself, so the upload is left unsigned.
    $CertificatePath = $null
    $DevCertificate = $false
    $env:MSIX_CERT_BASE64 = $null
    $out = Join-Path $out 'store'
}
$exe = Join-Path $root 'target\release\ottrterm-rs.exe'
if (-not (Test-Path $exe)) { throw "Missing $exe. Run 'cargo build --release' first." }

# MSIX versions have four numeric parts; the Store requires the last to be 0.
$cargoVersion = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' |
    Select-Object -First 1).Matches[0].Groups[1].Value
$parts = @(($cargoVersion -split '[.+-]')[0..2] | ForEach-Object { [int]$_ })
$version = "$($parts[0]).$($parts[1]).$($parts[2]).0"

# Newest Windows SDK tools.
$sdkBin = Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin' -Directory |
    Where-Object { $_.Name -match '^10\.' -and (Test-Path (Join-Path $_.FullName 'x64\makeappx.exe')) } |
    Sort-Object { [version]$_.Name } | Select-Object -Last 1
if (-not $sdkBin) { throw 'Windows SDK not found (need makeappx.exe).' }
$tools = Join-Path $sdkBin.FullName 'x64'
$makeappx = Join-Path $tools 'makeappx.exe'
$makepri = Join-Path $tools 'makepri.exe'
$signtool = Join-Path $tools 'signtool.exe'

$layout = Join-Path $out 'layout'
if (Test-Path $layout) { Remove-Item $layout -Recurse -Force }
New-Item -ItemType Directory -Force -Path (Join-Path $layout 'Assets') | Out-Null

Copy-Item $exe $layout
Copy-Item (Join-Path $root 'LICENSE') $layout

# --- Images, generated from the app icon PNGs ---------------------------------
Add-Type -AssemblyName System.Drawing
$icons = Join-Path $root 'assets\app-icons\linux\hicolor'
$master = Join-Path $icons '512x512\apps\ottrterm-rs.png'

function Save-Image([string]$source, [int]$width, [int]$height, [string]$name) {
    $src = [System.Drawing.Image]::FromFile($source)
    try {
        $bmp = New-Object System.Drawing.Bitmap $width, $height
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
        $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
        $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
        $g.Clear([System.Drawing.Color]::Transparent)
        # Square icon, centered, as large as the image allows.
        $side = [Math]::Min($width, $height)
        $g.DrawImage($src, [int](($width - $side) / 2), [int](($height - $side) / 2), $side, $side)
        $g.Dispose()
        $bmp.Save((Join-Path $layout "Assets\$name"), [System.Drawing.Imaging.ImageFormat]::Png)
        $bmp.Dispose()
    } finally { $src.Dispose() }
}

foreach ($scale in 100, 200) {
    $f = $scale / 100
    Save-Image $master (44 * $f) (44 * $f) "Square44x44Logo.scale-$scale.png"
    Save-Image $master (150 * $f) (150 * $f) "Square150x150Logo.scale-$scale.png"
    Save-Image $master (310 * $f) (150 * $f) "Wide310x150Logo.scale-$scale.png"
    Save-Image $master (50 * $f) (50 * $f) "StoreLogo.scale-$scale.png"
}
# Taskbar / Start list sizes. Use the hand-sized PNGs where there is one;
# "unplated" stops Windows drawing an accent-colored plate behind the icon.
foreach ($size in 16, 24, 32, 48, 256) {
    $src = Join-Path $icons "${size}x${size}\apps\ottrterm-rs.png"
    foreach ($suffix in '', '_altform-unplated') {
        Save-Image $src $size $size "Square44x44Logo.targetsize-$size$suffix.png"
    }
}

# --- Manifest -----------------------------------------------------------------
$manifest = Get-Content (Join-Path $root 'packaging\windows\AppxManifest.xml') -Raw
$manifest = $manifest.Replace('{{IDENTITY_NAME}}', $IdentityName).
    Replace('{{PUBLISHER}}', [Security.SecurityElement]::Escape($Publisher)).
    Replace('{{PUBLISHER_DISPLAY_NAME}}', [Security.SecurityElement]::Escape($PublisherDisplayName)).
    Replace('{{VERSION}}', $version)
Set-Content -Path (Join-Path $layout 'AppxManifest.xml') -Value $manifest -Encoding utf8

# --- Resource index, so Windows can pick the scale/size variants -------------
$priConfig = Join-Path $out 'priconfig.xml'
& $makepri createconfig /cf $priConfig /dq en-US /pv 10.0.0 /o | Out-Null
if ($LASTEXITCODE) { throw 'makepri createconfig failed' }
# The default config splits resources per scale into extra .pri files, which
# only bundles can use; keep everything in one resources.pri.
$cfg = [xml](Get-Content $priConfig -Raw)
foreach ($node in @($cfg.resources.packaging)) { if ($node) { [void]$cfg.resources.RemoveChild($node) } }
$cfg.Save($priConfig)
& $makepri new /pr $layout /cf $priConfig /mn (Join-Path $layout 'AppxManifest.xml') /of (Join-Path $layout 'resources.pri') /o | Out-Null
if ($LASTEXITCODE) { throw 'makepri new failed' }

# --- Pack -------------------------------------------------------------------
$msix = Join-Path $out "OttrTerm_${version}_x64.msix"
& $makeappx pack /d $layout /p $msix /o /h SHA256 | Out-Null
if ($LASTEXITCODE) { throw 'makeappx pack failed' }

# --- Sign -------------------------------------------------------------------
$tempPfx = $null
if (-not $CertificatePath -and $env:MSIX_CERT_BASE64) {
    $tempPfx = Join-Path $out 'signing.pfx'
    [IO.File]::WriteAllBytes($tempPfx, [Convert]::FromBase64String($env:MSIX_CERT_BASE64))
    $CertificatePath = $tempPfx
    $CertificatePassword = $env:MSIX_CERT_PASSWORD
}
if (-not $CertificatePath -and $DevCertificate) {
    # Self-signed, for testing only. It is exported next to the package and
    # removed from the certificate store again.
    $cert = New-SelfSignedCertificate -Type Custom -Subject $Publisher `
        -KeyUsage DigitalSignature -FriendlyName 'OttrTerm test signing' `
        -CertStoreLocation 'Cert:\CurrentUser\My' `
        -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
    try {
        $CertificatePassword = [Guid]::NewGuid().ToString('N')
        $CertificatePath = Join-Path $out 'OttrTerm-test.pfx'
        $secure = ConvertTo-SecureString $CertificatePassword -AsPlainText -Force
        Export-PfxCertificate -Cert $cert -FilePath $CertificatePath -Password $secure | Out-Null
        Export-Certificate -Cert $cert -FilePath (Join-Path $out 'OttrTerm-test.cer') | Out-Null
    } finally {
        Remove-Item "Cert:\CurrentUser\My\$($cert.Thumbprint)" -Force
    }
}

if ($CertificatePath) {
    $signArgs = @('sign', '/fd', 'SHA256', '/f', $CertificatePath)
    if ($CertificatePassword) { $signArgs += @('/p', $CertificatePassword) }
    $signArgs += $msix
    & $signtool @signArgs | Out-Null
    $signFailed = $LASTEXITCODE
    if ($tempPfx) { Remove-Item $tempPfx -Force }
    if ($signFailed) { throw 'signtool sign failed (does the certificate subject match -Publisher?)' }
    Write-Host "Signed $msix"
} else {
    if ($Store) {
        Write-Host "Ready to upload to Partner Center (the Store signs it)."
    } else {
        Write-Warning "Left $msix unsigned; Windows will not install it until it is signed."
    }
}
Write-Host "Built $msix (version $version)"
