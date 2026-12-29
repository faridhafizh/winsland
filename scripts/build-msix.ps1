#Requires -Version 5.1
<#
.SYNOPSIS
    Build, pack, sign, dan (opsional) install Winsland sebagai MSIX.

.DESCRIPTION
    1. cargo build --release
    2. Menyiapkan layout MSIX di target\msix\layout (exe, AppxManifest.xml, ikon dari assets\icon-512.png)
    3. Pack dengan makeappx.exe
    4. Tanda tangani dengan sertifikat self-signed development (CN=DevLocal)
    5. Install dengan Add-AppxPackage jika -Install diberikan

    Jika makeappx.exe / signtool.exe belum ada, script mengunduh
    Microsoft.Windows.SDK.BuildTools dari NuGet ke target\msix-tools.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\build-msix.ps1 -Install
#>
[CmdletBinding()]
param(
    [string]$Version = "1.0.0.0",
    [switch]$SkipBuild,
    [switch]$RegisterOnly,
    [switch]$Install,
    [string]$CertPfx = "",
    [string]$CertPassword = "dynamic-island-dev",
    [string]$SdkToolsVersion = "10.0.28000.3231"
)

$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
$Layout = Join-Path $RepoRoot "target\msix\layout"
$MsixDir = Join-Path $RepoRoot "dist"
$MsixPath = Join-Path $MsixDir ("Winsland_{0}_x64.msix" -f $Version)
$PackageName = "Winsland.Dev"

if ($Version -notmatch '^\d+\.\d+\.\d+\.\d+$') {
    throw "Version harus format a.b.c.d (contoh 1.0.0.0)."
}

function Invoke-AppxCommand {
    param([string]$Command)
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -Command $Command
    if ($LASTEXITCODE -ne 0) {
        throw "Perintah Appx gagal (exit $LASTEXITCODE)."
    }
}

function New-ScaledPng {
    param([string]$Source, [string]$Destination, [int]$Size)
    $img = [System.Drawing.Image]::FromFile($Source)
    try {
        $bmp = New-Object System.Drawing.Bitmap($Size, $Size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
        try {
            $g = [System.Drawing.Graphics]::FromImage($bmp)
            try {
                $g.CompositingMode = [System.Drawing.Drawing2D.CompositingMode]::SourceCopy
                $g.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
                $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
                $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
                $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
                $g.Clear([System.Drawing.Color]::Transparent)
                $g.DrawImage($img, (New-Object System.Drawing.Rectangle(0, 0, $Size, $Size)))
            } finally { $g.Dispose() }
            $bmp.Save($Destination, [System.Drawing.Imaging.ImageFormat]::Png)
        } finally { $bmp.Dispose() }
    } finally { $img.Dispose() }
}

function New-WideTile {
    param([string]$IconPath, [string]$Destination, [int]$Width = 310, [int]$Height = 150)
    $img = [System.Drawing.Image]::FromFile($IconPath)
    try {
        $bmp = New-Object System.Drawing.Bitmap($Width, $Height, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
        try {
            $g = [System.Drawing.Graphics]::FromImage($bmp)
            try {
                $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
                $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
                $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
                $rect = New-Object System.Drawing.Rectangle(0, 0, $Width, $Height)
                $top = [System.Drawing.ColorTranslator]::FromHtml("#2c333e")
                $bottom = [System.Drawing.ColorTranslator]::FromHtml("#11141a")
                $brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush($rect, $top, $bottom, 90.0)
                try { $g.FillRectangle($brush, $rect) } finally { $brush.Dispose() }
                $size = 122
                $x = [int](($Width - $size) / 2)
                $y = [int](($Height - $size) / 2)
                $g.DrawImage($img, (New-Object System.Drawing.Rectangle($x, $y, $size, $size)))
            } finally { $g.Dispose() }
            $bmp.Save($Destination, [System.Drawing.Imaging.ImageFormat]::Png)
        } finally { $bmp.Dispose() }
    } finally { $img.Dispose() }
}

function Find-SdkTool {
    param([string]$Name)
    $cmd = Get-Command $Name -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }

    $roots = @((Join-Path $RepoRoot "target\msix-tools"))
    foreach ($base in @(${env:ProgramFiles(x86)}, $env:ProgramFiles)) {
        if ($base) { $roots += (Join-Path $base "Windows Kits\10\bin") }
    }
    foreach ($root in $roots) {
        if ($root -and (Test-Path $root)) {
            $found = Get-ChildItem -Path $root -Recurse -Filter $Name -ErrorAction SilentlyContinue |
                Where-Object { $_.FullName -match '\\x64\\' } |
                Sort-Object FullName -Descending |
                Select-Object -First 1
            if ($found) { return $found.FullName }
        }
    }
    return $null
}

function Get-SdkTools {
    $makeappx = Find-SdkTool "makeappx.exe"
    $signtool = Find-SdkTool "signtool.exe"
    if ($makeappx -and $signtool) {
        return @{ MakeAppx = $makeappx; SignTool = $signtool }
    }

    Write-Host "==> Windows SDK tools belum ada; mengunduh Microsoft.Windows.SDK.BuildTools $SdkToolsVersion..." -ForegroundColor Yellow
    $toolsRoot = Join-Path $RepoRoot "target\msix-tools"
    New-Item -ItemType Directory -Force -Path $toolsRoot | Out-Null
    $archive = Join-Path $toolsRoot "sdk-buildtools-$SdkToolsVersion.zip"
    if (-not (Test-Path $archive)) {
        try {
            [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        } catch {}
        $url = "https://api.nuget.org/v3-flatcontainer/microsoft.windows.sdk.buildtools/$SdkToolsVersion/microsoft.windows.sdk.buildtools.$SdkToolsVersion.nupkg"
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $archive
    }
    $extractDir = Join-Path $toolsRoot $SdkToolsVersion
    if (-not (Test-Path $extractDir)) {
        Expand-Archive -Path $archive -DestinationPath $extractDir -Force
    }

    $makeappx = Find-SdkTool "makeappx.exe"
    $signtool = Find-SdkTool "signtool.exe"
    if (-not $makeappx -or -not $signtool) {
        throw "makeappx.exe / signtool.exe tidak ditemukan setelah ekstraksi BuildTools."
    }
    return @{ MakeAppx = $makeappx; SignTool = $signtool }
}

function Test-MachineTrustedCertificate {
    param([string]$Thumbprint)
    foreach ($storeName in @("TrustedPeople", "Root")) {
        try {
            $store = New-Object System.Security.Cryptography.X509Certificates.X509Store($storeName, "LocalMachine")
            $store.Open([System.Security.Cryptography.X509Certificates.OpenFlags]::ReadOnly)
            try {
                if ($store.Certificates | Where-Object { $_.Thumbprint -eq $Thumbprint }) { return $true }
            } finally { $store.Close() }
        } catch {}
    }
    return $false
}

function Ensure-MachineTrustedCertificate {
    param([string]$CerPath)
    $cert = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2($CerPath)
    if (Test-MachineTrustedCertificate $cert.Thumbprint) { return }

    Write-Host "==> Mempercayai sertifikat development di LocalMachine\TrustedPeople (butuh izin Administrator/UAC)..." -ForegroundColor Yellow
    $isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    if ($isAdmin) {
        & certutil.exe -addstore -f TrustedPeople $CerPath | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "certutil gagal menambahkan sertifikat (exit $LASTEXITCODE)." }
    } else {
        try {
            $arg = "-NoProfile -ExecutionPolicy Bypass -Command `"& certutil.exe -addstore -f TrustedPeople '$CerPath'`""
            $proc = Start-Process -FilePath "powershell.exe" -ArgumentList $arg -Verb RunAs -Wait -PassThru
            if ($proc.ExitCode -ne 0) { throw "Elevated certutil gagal (exit $($proc.ExitCode))." }
        } catch {
            throw "Sertifikat belum dipercaya. Setujui prompt UAC saat script berjalan, atau jalankan manual sebagai admin: certutil -addstore -f TrustedPeople `"$CerPath`""
        }
    }
    if (-not (Test-MachineTrustedCertificate $cert.Thumbprint)) {
        throw "Sertifikat masih belum dipercaya. Jalankan manual sebagai admin: certutil -addstore -f TrustedPeople `"$CerPath`""
    }
}

function Trust-DevCertificate {
    param([string]$CerPath)
    $cert = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2($CerPath)
    # Cukup TrustedPeople (CurrentUser): tidak memunculkan dialog konfirmasi Root store.
    # Jika Add-AppxPackage masih menolak sertifikat, jalankan sekali sebagai admin:
    #   certutil -addstore TrustedPeople <path>\target\msix\devcert.cer
    foreach ($storeName in @("TrustedPeople")) {
        try {
            $store = New-Object System.Security.Cryptography.X509Certificates.X509Store($storeName, "CurrentUser")
            $store.Open([System.Security.Cryptography.X509Certificates.OpenFlags]::ReadWrite)
            try {
                $already = $store.Certificates | Where-Object { $_.Thumbprint -eq $cert.Thumbprint }
                if (-not $already) {
                    $store.Add($cert)
                }
            } finally { $store.Close() }
        } catch {
            Write-Warning "Gagal menambahkan sertifikat ke CurrentUser\${storeName}: $($_.Exception.Message)"
        }
    }
}

# ---------------------------------------------------------------------------
# 1. Build release
# ---------------------------------------------------------------------------
if (-not $SkipBuild) {
    Write-Host "==> cargo build --release" -ForegroundColor Cyan
    Push-Location $RepoRoot
    try {
        & cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build gagal (exit $LASTEXITCODE)." }
    } finally { Pop-Location }
}

$exe = Join-Path $RepoRoot "target\release\winsland.exe"
if (-not (Test-Path $exe)) {
    throw "Exe tidak ditemukan: $exe. Jalankan tanpa -SkipBuild."
}

# ---------------------------------------------------------------------------
# 2. Siapkan layout MSIX
# ---------------------------------------------------------------------------
Write-Host "==> Menyiapkan layout MSIX" -ForegroundColor Cyan
if (Test-Path $Layout) { Remove-Item -Recurse -Force $Layout }
$assetsDir = Join-Path $Layout "Assets"
New-Item -ItemType Directory -Force -Path $assetsDir | Out-Null
Copy-Item $exe (Join-Path $Layout "winsland.exe")

$manifestText = Get-Content (Join-Path $RepoRoot "appx\AppxManifest.xml") -Raw -Encoding UTF8
$manifestText = $manifestText -replace '(<Identity\b[^>]*\bVersion=")[^"]+(")', ('${1}' + $Version + '${2}')
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
[IO.File]::WriteAllText((Join-Path $Layout "AppxManifest.xml"), $manifestText, $utf8NoBom)

Add-Type -AssemblyName System.Drawing
$sourceIcon = Join-Path $RepoRoot "assets\icon-512.png"
if (-not (Test-Path $sourceIcon)) { throw "Ikon sumber tidak ditemukan: $sourceIcon" }
New-ScaledPng $sourceIcon (Join-Path $assetsDir "Square44x44Logo.png") 44
New-ScaledPng $sourceIcon (Join-Path $assetsDir "Square150x150Logo.png") 150
New-ScaledPng $sourceIcon (Join-Path $assetsDir "Square310x310Logo.png") 310
New-ScaledPng $sourceIcon (Join-Path $assetsDir "StoreLogo.png") 50
New-WideTile $sourceIcon (Join-Path $assetsDir "Wide310x150Logo.png")

# ---------------------------------------------------------------------------
# Mode dev: registrasi loose layout (tanpa pack/sign, butuh Developer Mode)
# ---------------------------------------------------------------------------
if ($RegisterOnly) {
    $manifestPath = Join-Path $Layout "AppxManifest.xml"
    Write-Host "==> Registrasi loose layout (developer mode)" -ForegroundColor Cyan
    $cmd = "`$ErrorActionPreference='Stop'; " +
           "Get-Process -Name 'winsland' -ErrorAction SilentlyContinue | Stop-Process -Force; " +
           "Get-AppxPackage -Name '$PackageName' -ErrorAction SilentlyContinue | Remove-AppxPackage -ErrorAction SilentlyContinue; " +
           "Add-AppxPackage -Register '$manifestPath' -ForceApplicationShutdown"
    Invoke-AppxCommand $cmd
    Write-Host "OK: paket $PackageName terdaftar (loose layout) dari $Layout" -ForegroundColor Green
    return
}

# ---------------------------------------------------------------------------
# 3. Pack MSIX
# ---------------------------------------------------------------------------
$tools = Get-SdkTools
New-Item -ItemType Directory -Force -Path $MsixDir | Out-Null
Write-Host "==> makeappx pack" -ForegroundColor Cyan
& $tools.MakeAppx pack /d $Layout /p $MsixPath /o
if ($LASTEXITCODE -ne 0) { throw "makeappx gagal (exit $LASTEXITCODE)." }

# ---------------------------------------------------------------------------
# 4. Sign MSIX
# ---------------------------------------------------------------------------
$certDir = Join-Path $RepoRoot "target\msix"
New-Item -ItemType Directory -Force -Path $certDir | Out-Null
$cerPath = Join-Path $certDir "devcert.cer"

if ($CertPfx) {
    if (-not (Test-Path $CertPfx)) { throw "PFX tidak ditemukan: $CertPfx" }
    $pfxPath = (Resolve-Path $CertPfx).Path
} else {
    $pfxPath = Join-Path $certDir "devcert.pfx"
    if (-not (Test-Path $pfxPath)) {
        Write-Host "==> Membuat sertifikat self-signed development (CN=DevLocal)" -ForegroundColor Cyan
        $cert = New-SelfSignedCertificate -Type Custom `
            -Subject "CN=DevLocal" `
            -KeyUsage DigitalSignature `
            -FriendlyName "Winsland Dev Signing" `
            -CertStoreLocation "Cert:\CurrentUser\My" `
            -NotAfter (Get-Date).AddYears(3) `
            -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}")
        $secure = ConvertTo-SecureString -String $CertPassword -Force -AsPlainText
        Export-PfxCertificate -Cert $cert -FilePath $pfxPath -Password $secure | Out-Null
        Export-Certificate -Cert $cert -FilePath $cerPath | Out-Null
    }
}

if (-not (Test-Path $cerPath)) {
    # Ekspor sertifikat publik dari PFX agar bisa dipercaya untuk sideloading.
    $pfxCert = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2($pfxPath, $CertPassword)
    $cerBytes = $pfxCert.Export([System.Security.Cryptography.X509Certificates.X509ContentType]::Cert)
    [IO.File]::WriteAllBytes($cerPath, $cerBytes)
}
Trust-DevCertificate $cerPath

Write-Host "==> signtool sign" -ForegroundColor Cyan
& $tools.SignTool sign /fd SHA256 /f $pfxPath /p $CertPassword $MsixPath
if ($LASTEXITCODE -ne 0) { throw "signtool gagal (exit $LASTEXITCODE)." }

Write-Host "OK: MSIX siap -> $MsixPath" -ForegroundColor Green

# ---------------------------------------------------------------------------
# 5. Opsional: install
# ---------------------------------------------------------------------------
if ($Install) {
    Ensure-MachineTrustedCertificate $cerPath
    Write-Host "==> Install MSIX" -ForegroundColor Cyan
    $cmd = "`$ErrorActionPreference='Stop'; " +
           "Get-Process -Name 'winsland' -ErrorAction SilentlyContinue | Stop-Process -Force; " +
           "Get-AppxPackage -Name '$PackageName' -ErrorAction SilentlyContinue | Remove-AppxPackage -ErrorAction SilentlyContinue; " +
           "Add-AppxPackage -Path '$MsixPath' -ForceApplicationShutdown"
    Invoke-AppxCommand $cmd
    Write-Host "OK: terpasang. Buka 'Winsland' dari Start Menu." -ForegroundColor Green
    Write-Host "    Autostart saat logon aktif lewat StartupTask (bisa diatur di Settings > Apps > Startup)."
}
