param(
    [string]$ImagesDir = "",
    [string]$OutDir = "",
    [switch]$SkipBuild,
    [switch]$OpenGallery
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $RepoRoot "e2e-output"
}

if (-not $SkipBuild) {
    Write-Host "==> Running all workspace unit & integration tests..." -ForegroundColor Cyan
    & (Join-Path $RepoRoot "build.ps1") test --workspace
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    Write-Host "==> Building release binaries (tokentool + tokentool-e2e)..." -ForegroundColor Cyan
    & (Join-Path $RepoRoot "build.ps1") build --release --bins
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

$TokentoolExe = Join-Path $RepoRoot "target\release\tokentool.exe"
$SuiteExe     = Join-Path $RepoRoot "target\release\tokentool-e2e.exe"

$SuiteArgs = @("--out", $OutDir, "--cli-exe", $TokentoolExe)
if (-not [string]::IsNullOrWhiteSpace($ImagesDir)) {
    $SuiteArgs += @("--images", $ImagesDir)
}

Write-Host "==> Running Exhaustive E2E Stress & Showcase Routine..." -ForegroundColor Cyan
& $SuiteExe @SuiteArgs
$rc = $LASTEXITCODE
if ($rc -ne 0) {
    Write-Error "E2E suite reported failures (exit code $rc)."
    exit $rc
}

$Gallery = Join-Path $OutDir "index.html"
Write-Host ""
Write-Host "ALL E2E CHECKS PASSED! Open gallery: $Gallery" -ForegroundColor Green
if ($OpenGallery -and (Test-Path $Gallery)) {
    Start-Process $Gallery
}
exit 0
