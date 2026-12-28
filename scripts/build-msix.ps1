<#
Build an MSIX package for the Microsoft Store from the already-built Tauri release binary
(`src-tauri/target/release/screenshot-app.exe`).

  # Store-ready package (uses Partner Center identity values):
  powershell -ExecutionPolicy Bypass -File scripts\build-msix.ps1 `
    -IdentityName "<Package/Identity/Name>" `
    -Publisher "CN=<GUID>" `
    -PublisherDisplayName "Your Name"

  # Or set env vars MS_STORE_IDENTITY_NAME, MS_STORE_PUBLISHER, MS_STORE_PUBLISHER_DISPLAY_NAME.
  # Local packaging smoke test (placeholder identity):
  powershell -ExecutionPolicy Bypass -File scripts\build-msix.ps1 -LocalTest
#>
param(
  [string]$IdentityName = $env:MS_STORE_IDENTITY_NAME,
  [string]$Publisher = $env:MS_STORE_PUBLISHER,
  [string]$PublisherDisplayName = $env:MS_STORE_PUBLISHER_DISPLAY_NAME,
  [string]$ExePath = '',
  [string]$OutDir = '',
  [switch]$LocalTest
)
$ErrorActionPreference = 'Stop'
$Root = Split-Path $PSScriptRoot -Parent
$Conf = Get-Content (Join-Path $Root 'src-tauri\tauri.conf.json') -Raw | ConvertFrom-Json
$Version = $Conf.version
if ($Version -notmatch '^\d+\.\d+\.\d+$') {
  throw "Unexpected version in tauri.conf.json: $Version"
}
$MsixVersion = "$Version.0"

if ($LocalTest) {
  if (-not $IdentityName) { $IdentityName = 'SkyShot.LocalTest' }
  if (-not $Publisher) { $Publisher = 'CN=SkyShotLocalTest' }
  if (-not $PublisherDisplayName) { $PublisherDisplayName = 'Sky Shot Local Test' }
}

if (-not $IdentityName -or -not $Publisher -or -not $PublisherDisplayName) {
  throw "Missing Partner Center identity. Pass -IdentityName, -Publisher, -PublisherDisplayName (or set MS_STORE_* env vars, or use -LocalTest)."
}

if (-not $ExePath) {
  $ExePath = Join-Path $Root 'src-tauri\target\release\screenshot-app.exe'
}
if (-not (Test-Path $ExePath)) {
  throw "Release binary not found at $ExePath. Run 'npm run tauri build' (or 'cargo build --release') first."
}

function Find-MakeAppx {
  $inPath = Get-Command makeappx.exe -ErrorAction SilentlyContinue
  if ($inPath) { return $inPath.Source }
  $kits = 'C:\Program Files (x86)\Windows Kits\10\bin'
  if (Test-Path $kits) {
    $found = Get-ChildItem $kits -Directory |
      Sort-Object Name -Descending |
      ForEach-Object { Join-Path $_.FullName 'x64\makeappx.exe' } |
      Where-Object { Test-Path $_ } |
      Select-Object -First 1
    if ($found) { return $found }
  }
  throw "makeappx.exe not found. Install the Windows 10/11 SDK."
}

function Xml-Escape([string]$s) {
  [System.Security.SecurityElement]::Escape($s)
}

$MakeAppx = Find-MakeAppx
if (-not $OutDir) {
  $OutDir = Join-Path $Root 'src-tauri\target\release\bundle\msix'
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$Stage = Join-Path $env:TEMP ("skyshot-msix-stage-" + [Guid]::NewGuid().ToString('N'))
$Assets = Join-Path $Stage 'Assets'
New-Item -ItemType Directory -Force -Path $Assets | Out-Null

try {
  Copy-Item $ExePath (Join-Path $Stage 'screenshot-app.exe')

  $IconDir = Join-Path $Root 'src-tauri\icons'
  $RequiredIcons = @(
    'StoreLogo.png',
    'Square44x44Logo.png',
    'Square71x71Logo.png',
    'Square150x150Logo.png'
  )
  foreach ($icon in $RequiredIcons) {
    $src = Join-Path $IconDir $icon
    if (-not (Test-Path $src)) { throw "Missing required Store icon: $src" }
    Copy-Item $src (Join-Path $Assets $icon)
  }

  $Template = [IO.File]::ReadAllText((Join-Path $Root 'src-tauri\msix\AppxManifest.xml.template'))
  $Manifest = $Template `
    -replace '\{\{IDENTITY_NAME\}\}', (Xml-Escape $IdentityName) `
    -replace '\{\{PUBLISHER\}\}', (Xml-Escape $Publisher) `
    -replace '\{\{PUBLISHER_DISPLAY_NAME\}\}', (Xml-Escape $PublisherDisplayName) `
    -replace '\{\{VERSION\}\}', $MsixVersion

  $Utf8NoBom = New-Object Text.UTF8Encoding $false
  [IO.File]::WriteAllText((Join-Path $Stage 'AppxManifest.xml'), $Manifest, $Utf8NoBom)

  $OutFile = Join-Path $OutDir "Sky.Shot_${Version}_x64.msix"
  Write-Host "Packing $OutFile with $MakeAppx..."
  & $MakeAppx pack /d $Stage /p $OutFile /o
  if ($LASTEXITCODE -ne 0) {
    throw "makeappx.exe failed with exit code $LASTEXITCODE"
  }
  $mb = [Math]::Round((Get-Item $OutFile).Length / 1MB, 2)
  Write-Host "Built MSIX: $OutFile ($mb MB)"
} finally {
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $Stage
}
