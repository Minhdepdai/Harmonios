param(
    [switch]$SkipHvigor
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$CargoToml = Join-Path $RepoRoot "rust-core\Cargo.toml"

Write-Host "[1/4] Running Rust workspace unit tests (-D warnings)..." -ForegroundColor Cyan
$env:RUSTFLAGS = "-D warnings"
cargo test --manifest-path $CargoToml --workspace
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[2/4] Cross-checking aarch64-unknown-linux-ohos..." -ForegroundColor Cyan
cargo check --manifest-path $CargoToml --workspace --target aarch64-unknown-linux-ohos
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[3/4] Building lite-pack release CLI..." -ForegroundColor Cyan
cargo build --manifest-path $CargoToml --package lite-pack --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

if (-not $SkipHvigor) {
    Write-Host "[4/4] Building HarmonyOS HSP/HAP modules (base_runtime, base_ioscache, app_template)..." -ForegroundColor Cyan
    if (-not $env:DEVECO_SDK_HOME) {
        $env:DEVECO_SDK_HOME = "C:\Program Files\Huawei\DevEco Studio\sdk"
    }
    $hv = "C:\Program Files\Huawei\DevEco Studio\tools\hvigor\bin\hvigorw.bat"
    if (-not (Test-Path $hv)) {
        throw "hvigorw.bat not found at $hv"
    }
    Push-Location (Join-Path $RepoRoot "ohos")
    try {
        & $hv default@PackageHsp -p module=base_runtime@default -p product=default --no-daemon
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        & $hv default@PackageHsp -p module=base_ioscache@default -p product=default --no-daemon
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        & $hv assembleHap -p module=app_template@default -p product=default --no-daemon
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } finally {
        Pop-Location
    }
}

Write-Host "HarmoniosLite build_all.ps1 completed successfully." -ForegroundColor Green
