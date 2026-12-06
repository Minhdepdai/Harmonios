param(
  [string]$OutDir = "",
  [string]$AppVersion = "0.2.0",
  [string]$RuntimeDir = "",
  [string]$ToolchainDir = "",
  [switch]$SkipInnoSetup
)

$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$InstallerDir = (Resolve-Path (Join-Path $ScriptDir "..")).Path
$RepoRoot = (Resolve-Path (Join-Path $InstallerDir "..\..")).Path
if ([string]::IsNullOrWhiteSpace($OutDir)) {
  $OutDir = Join-Path $InstallerDir "dist\windows"
}

if (Test-Path $OutDir) { Remove-Item -Recurse -Force $OutDir }
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

Write-Host "==> [1/4] Staging runtime HAP/HSP templates & Windows toolchains..."
$StageRes = Join-Path $OutDir "staged-resources"
$PyArgs = @(
  (Join-Path $ScriptDir "prepare_bundle_resources.py"),
  "--root", $RepoRoot,
  "--out", $StageRes,
  "--target-os", "windows"
)
if ($RuntimeDir) { $PyArgs += @("--runtime-dir", $RuntimeDir) }
if ($ToolchainDir) { $PyArgs += @("--toolchain-dir", $ToolchainDir) }
python @PyArgs
if ($LASTEXITCODE -ne 0) { throw "prepare_bundle_resources.py failed" }

Write-Host "==> [2/4] Packaging Windows app via nsh package (--target windows)..."
$NshOut = Join-Path $OutDir "nsh-out"
$IconPath = Join-Path $RepoRoot "docs\branding\guoyitong-icon.png"
$NshArgs = @(
  "package",
  "--target", "windows",
  "--name", "Harmonios Installer",
  "--id", "org.harmonios.installer",
  "--app-version", $AppVersion,
  "-o", $NshOut
)
if (Test-Path $IconPath) { $NshArgs += @("--icon", $IconPath) }
$NshArgs += $InstallerDir

$env:RUSTC_WRAPPER = ""
& nsh @NshArgs
if ($LASTEXITCODE -ne 0) { throw "nsh package --target windows failed" }

# Locate the directory containing the packaged .exe
$ExeFile = Get-ChildItem -Path $NshOut -Recurse -Filter "*.exe" | Select-Object -First 1
if (-not $ExeFile) { throw "No .exe produced under $NshOut" }
$AppDir = $ExeFile.Directory.FullName

Write-Host "==> [3/4] Embedding runtime HAP/HSP, neutral shell templates & toolchains into $AppDir..."
Copy-Item -Recurse -Force (Join-Path $StageRes "runtime") (Join-Path $AppDir "runtime")
Copy-Item -Recurse -Force (Join-Path $StageRes "templates") (Join-Path $AppDir "templates")
Copy-Item -Recurse -Force (Join-Path $StageRes "toolchains") (Join-Path $AppDir "toolchains")
Copy-Item -Force (Join-Path $StageRes "bundle-manifest.json") (Join-Path $AppDir "bundle-manifest.json")

Write-Host "==> [4/4] Creating portable ZIP and Windows Setup .exe (Inno Setup)..."
$ZipPath = Join-Path $OutDir "Harmonios-Installer-$AppVersion-windows-x64-portable.zip"
Compress-Archive -Path (Join-Path $AppDir "*") -DestinationPath $ZipPath -Force
Write-Host "Portable ZIP: $ZipPath"

if (-not $SkipInnoSetup) {
  $Iscc = Get-Command "ISCC.exe" -ErrorAction SilentlyContinue
  if (-not $Iscc) {
    $Cand = "C:\Program Files (x86)\Inno Setup 6\ISCC.exe"
    if (Test-Path $Cand) { $Iscc = Get-Item $Cand }
  }
  if ($Iscc) {
    $IssFile = Join-Path $ScriptDir "harmonios-installer.iss"
    & $Iscc.FullName `
      "/DMyAppVersion=$AppVersion" `
      "/DMyAppSourceDir=$AppDir" `
      "/DMyOutputDir=$OutDir" `
      "/DMyAppExeName=$($ExeFile.Name)" `
      $IssFile
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup compilation failed" }
  } else {
    Write-Warning "ISCC.exe (Inno Setup 6) not found; skipped Setup .exe build (portable ZIP is ready)."
  }
}

Remove-Item -Recurse -Force $StageRes
Get-ChildItem -Path $OutDir -File | Format-Table Name, Length
