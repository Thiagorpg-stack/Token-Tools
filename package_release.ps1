<#
.SYNOPSIS
    Build and package official TokenTool-RS distribution archives into .\release\.

.DESCRIPTION
    Produces clean, self-contained, license-safe distribution packages:
      - release\TokenTool-v<ver>-windows-x64.zip  (Portable Windows x64 Desktop + CLI)
      - release\TokenTool-v<ver>-web.zip          (Static WebAssembly bundle + local launcher)
      - release\SHA256SUMS.txt                    (SHA-256 verification digests)

.EXAMPLE
    .\package_release.ps1             # Full release build (Desktop + Web) + package ZIPs
    .\package_release.ps1 -SkipBuild  # Package already-built target\release & dist-web artifacts
#>

param(
    [switch]$SkipBuild,
    [string]$OutDir = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path $RepoRoot "release"
}

# Read workspace version directly from Cargo.toml
$cargoToml = Get-Content -LiteralPath (Join-Path $RepoRoot "Cargo.toml") -Raw
if ($cargoToml -match '(?ms)\[workspace\.package\].*?^\s*version\s*=\s*"([^"]+)"') {
    $Version = $Matches[1]
} else {
    throw "Could not parse [workspace.package] version from Cargo.toml"
}

Write-Host "=== Packaging TokenTool v$Version ===" -ForegroundColor Cyan

if (-not $SkipBuild) {
    Write-Host "`n[1/3] Building Windows x64 release binary (tokentool.exe)..." -ForegroundColor Yellow
    & (Join-Path $RepoRoot "build.ps1") build --release --bin tokentool
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    Write-Host "`n[2/3] Building Browser WebAssembly release bundle (dist-web/)..." -ForegroundColor Yellow
    & (Join-Path $RepoRoot "build_web.ps1") -Mode build
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
} else {
    Write-Host "Skipping compile step (-SkipBuild specified); using existing release artifacts." -ForegroundColor DarkGray
}

$exePath  = Join-Path $RepoRoot "target\release\tokentool.exe"
$distWeb  = Join-Path $RepoRoot "dist-web"
$licPath  = Join-Path $RepoRoot "LICENSE"
$specLic  = Join-Path $RepoRoot "crates\tokentool-app\assets\icons\LICENSE-SPECTRUM-ICONS.txt"

if (-not (Test-Path -LiteralPath $exePath)) { throw "Missing release binary: $exePath" }
if (-not (Test-Path -LiteralPath (Join-Path $distWeb "index.html"))) { throw "Missing Web bundle: $distWeb\index.html" }

# Remove any leftover Trunk lock file in dist-web
$trunkLock = Join-Path $distWeb ".trunk-lock"
if (Test-Path -LiteralPath $trunkLock) {
    Remove-Item -LiteralPath $trunkLock -Force -ErrorAction SilentlyContinue
}

Write-Host "`n[3/3] Staging clean archives in $OutDir ..." -ForegroundColor Yellow
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

$stageRoot = Join-Path $OutDir ".staging"
if (Test-Path -LiteralPath $stageRoot) {
    Remove-Item -LiteralPath $stageRoot -Recurse -Force
}

$desktopName = "TokenTool-v$Version-windows-x64"
$webName     = "TokenTool-v$Version-web"
$desktopStage = Join-Path $stageRoot $desktopName
$webStage     = Join-Path $stageRoot $webName
New-Item -ItemType Directory -Force -Path $desktopStage | Out-Null
New-Item -ItemType Directory -Force -Path $webStage | Out-Null

# --- Desktop Portable Bundle ---
Copy-Item -LiteralPath $exePath -Destination (Join-Path $desktopStage "tokentool.exe") -Force
Copy-Item -LiteralPath $licPath -Destination (Join-Path $desktopStage "LICENSE") -Force
if (Test-Path -LiteralPath $specLic) {
    Copy-Item -LiteralPath $specLic -Destination (Join-Path $desktopStage "LICENSE-SPECTRUM-ICONS.txt") -Force
}

$desktopReadme = @"
TokenTool v$Version — Portable Windows x64 Edition (Desktop GUI + CLI)
======================================================================

QUICK START (EN)
----------------
1. Double-click tokentool.exe to launch the studio — no installer, no Java, no internet required.
2. Ships with 24 original royalty-free procedural frames out of the box.
   Custom overlays and settings are stored under: %USERPROFILE%\.tokentool-rptools\
3. Full CLI support is built into the same executable:
     tokentool.exe --help
     tokentool.exe render  --portrait hero.png --out hero.webp --size 256 --smart-frame
     tokentool.exe batch   --input portraits\ --out tokens.zip --size 256 --format webp
     tokentool.exe print   --input tokens\ --mode standees --paper a4 --out standees.pdf
     tokentool.exe animate --portrait hero.png --preset blazing-boss --out hero_boss.webm
4. Optional Add-Ons:
   - PDFium vector page rendering: place x64 pdfium.dll next to tokentool.exe.
   - Neural ONNX background removal: click "Get U2NetP ONNX" inside Portrait Options (requires Python + onnxruntime).

INICIO RAPIDO (PT-BR)
---------------------
1. De duplo clique em tokentool.exe para abrir o estudio — sem instalador, sem Java e 100% offline.
2. Ja inclui 24 molduras procedurais originais prontas para uso e idioma Portugues (Brasil) em Help -> Language.
3. Suas molduras e configuracoes ficam salvas em: %USERPROFILE%\.tokentool-rptools\

License: MIT (see LICENSE and LICENSE-SPECTRUM-ICONS.txt).
"@
[System.IO.File]::WriteAllText((Join-Path $desktopStage "README.txt"), $desktopReadme, (New-Object System.Text.UTF8Encoding($false)))

# --- Web Static Bundle (strictly clean Trunk outputs — never packages user's local overlays/) ---
$headersPath = Join-Path $distWeb "_headers"
if (-not (Test-Path -LiteralPath $headersPath)) {
    $defaultHeaders = @"
/*
  X-Content-Type-Options: nosniff
  X-Frame-Options: SAMEORIGIN
  Referrer-Policy: no-referrer
  Permissions-Policy: camera=(), microphone=(), geolocation=()
  Strict-Transport-Security: max-age=31536000; includeSubDomains
  Content-Security-Policy: default-src 'self'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval' blob: https://cdn.jsdelivr.net; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; connect-src 'self' https: data: blob:; worker-src 'self' blob:; object-src 'none'; base-uri 'self'; frame-ancestors 'self'

/index.html
  Cache-Control: public, max-age=0, must-revalidate

/*.wasm
  Content-Type: application/wasm
  Cache-Control: public, max-age=31536000, immutable

/*.js
  Cache-Control: public, max-age=31536000, immutable

/ai_worker.js
  Cache-Control: public, max-age=0, must-revalidate
"@
    [System.IO.File]::WriteAllText($headersPath, ($defaultHeaders -replace "`r`n", "`n") + "`n", (New-Object System.Text.UTF8Encoding($false)))
}
$allowedWebFiles = Get-ChildItem -LiteralPath $distWeb -File | Where-Object {
    $_.Name -ne ".trunk-lock" -and (
        $_.Name -in @("index.html", "ai_worker.js", "_headers", "logo.svg", "tokentool.ico", "apple-touch-icon.png") -or
        $_.Name -like "tokentool-*.js" -or
        $_.Name -like "tokentool-*_bg.wasm"
    )
}
if ($allowedWebFiles.Count -lt 4) {
    throw "Unexpectedly few static web files found in $distWeb (found $($allowedWebFiles.Count))"
}
foreach ($f in $allowedWebFiles) {
    Copy-Item -LiteralPath $f.FullName -Destination (Join-Path $webStage $f.Name) -Force
}
Copy-Item -LiteralPath $licPath -Destination (Join-Path $webStage "LICENSE") -Force
if (Test-Path -LiteralPath $specLic) {
    Copy-Item -LiteralPath $specLic -Destination (Join-Path $webStage "LICENSE-SPECTRUM-ICONS.txt") -Force
}

# Standalone zero-dependency local HTTP server for extracted Web ZIP (no Rust or repo required)
$serveLocalPs1 = @'
param(
    [int]$Port = 8080,
    [switch]$Open
)
$ErrorActionPreference = "Stop"
$RootDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$RootFull = [System.IO.Path]::GetFullPath($RootDir).TrimEnd('\') + '\'
$Url = "http://127.0.0.1:$Port/"

Write-Host "Serving TokenTool Browser from $RootDir at $Url" -ForegroundColor Green
Write-Host "Press Ctrl+C to stop the local server." -ForegroundColor DarkGray

if ($Open) {
    Start-Job -ScriptBlock { param($u) Start-Sleep -Milliseconds 600; Start-Process $u } -ArgumentList $Url | Out-Null
}

$py = Get-Command python -ErrorAction SilentlyContinue
if ($py) {
    $pyCode = "import sys, http.server, functools, mimetypes; mimetypes.add_type('application/wasm', '.wasm'); mimetypes.add_type('application/javascript', '.mjs'); mimetypes.add_type('application/octet-stream', '.onnx'); h = functools.partial(http.server.SimpleHTTPRequestHandler, directory=sys.argv[1]); http.server.ThreadingHTTPServer(('127.0.0.1', int(sys.argv[2])), h).serve_forever()"
    & $py.Source -I -c $pyCode $RootDir $Port
    exit $LASTEXITCODE
}

$listener = New-Object System.Net.HttpListener
$listener.Prefixes.Add($Url)
$listener.Start()
$mime = @{
    ".html" = "text/html; charset=utf-8"
    ".js"   = "application/javascript; charset=utf-8"
    ".mjs"  = "application/javascript; charset=utf-8"
    ".wasm" = "application/wasm"
    ".onnx" = "application/octet-stream"
    ".css"  = "text/css; charset=utf-8"
    ".png"  = "image/png"
    ".webp" = "image/webp"
    ".svg"  = "image/svg+xml"
    ".ico"  = "image/x-icon"
    ".txt"  = "text/plain; charset=utf-8"
    ".toml" = "text/plain; charset=utf-8"
    ".psd"  = "application/octet-stream"
}
try {
    while ($listener.IsListening) {
        $ctx = $listener.GetContext()
        try {
            $reqPath = [System.Uri]::UnescapeDataString($ctx.Request.Url.AbsolutePath).TrimStart('/')
            if ([string]::IsNullOrEmpty($reqPath)) { $reqPath = "index.html" }
            $candidate = Join-Path $RootDir ($reqPath -replace '/', '\')
            $resolved = [System.IO.Path]::GetFullPath($candidate)
            $inside = $resolved.StartsWith($RootFull, [System.StringComparison]::OrdinalIgnoreCase)
            if ($inside -and (Test-Path -LiteralPath $resolved -PathType Leaf)) {
                $ext = [System.IO.Path]::GetExtension($resolved).ToLowerInvariant()
                $ctx.Response.ContentType = if ($mime.ContainsKey($ext)) { $mime[$ext] } else { "application/octet-stream" }
                $bytes = [System.IO.File]::ReadAllBytes($resolved)
                $ctx.Response.ContentLength64 = $bytes.Length
                $ctx.Response.OutputStream.Write($bytes, 0, $bytes.Length)
            } else {
                $ctx.Response.StatusCode = 404
            }
        } catch {
            try { $ctx.Response.StatusCode = 500 } catch {}
        } finally {
            try { $ctx.Response.OutputStream.Close() } catch {}
        }
    }
} finally {
    $listener.Stop()
}
'@
[System.IO.File]::WriteAllText((Join-Path $webStage "serve_local.ps1"), $serveLocalPs1, (New-Object System.Text.UTF8Encoding($false)))

$launchBat = @"
@echo off
title TokenTool v$Version - Browser Edition (http://127.0.0.1:8080)
cd /d "%~dp0"
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0serve_local.ps1" -Port 8080 -Open
pause
"@
[System.IO.File]::WriteAllText((Join-Path $webStage "Launch_TokenTool_Web.bat"), $launchBat, (New-Object System.Text.UTF8Encoding($false)))

$webReadme = @"
TokenTool v$Version — Browser WebAssembly Edition (100% Local)
==============================================================

RUN LOCALLY ON WINDOWS
----------------------
Double-click Launch_TokenTool_Web.bat — it starts a local HTTP server on http://127.0.0.1:8080/
and opens TokenTool in your default browser (modern browsers require HTTP/HTTPS for WebAssembly).

DEPLOY TO ANY STATIC HOST
-------------------------
Upload index.html, ai_worker.js, _headers, tokentool-*.js, tokentool-*_bg.wasm, logo.svg,
tokentool.ico, and apple-touch-icon.png to GitHub Pages, Cloudflare Pages, Netlify, Vercel,
or any static web server.
All URLs are relative (./), so subpath hosting works out of the box with zero backend required.

All image editing, AI cutout, PDF extraction, printable sheets, and animation rendering run
100% locally inside your browser — no artwork is ever uploaded to any server.

License: MIT (see LICENSE and LICENSE-SPECTRUM-ICONS.txt).
"@
[System.IO.File]::WriteAllText((Join-Path $webStage "README.txt"), $webReadme, (New-Object System.Text.UTF8Encoding($false)))

# --- Create Portable Cross-Platform ZIP Archives (forward-slash entry names) ---
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

function New-CleanZip {
    param([string]$SourceFolder, [string]$ZipPath, [string]$RootPrefix)
    if (Test-Path -LiteralPath $ZipPath) { Remove-Item -LiteralPath $ZipPath -Force }
    $zip = [System.IO.Compression.ZipFile]::Open($ZipPath, [System.IO.Compression.ZipArchiveMode]::Create)
    try {
        $srcFull = [System.IO.Path]::GetFullPath($SourceFolder).TrimEnd('\') + '\'
        Get-ChildItem -LiteralPath $SourceFolder -Recurse -File | Sort-Object FullName | ForEach-Object {
            $rel = $_.FullName.Substring($srcFull.Length) -replace '\\', '/'
            $entryName = "$RootPrefix/$rel"
            [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                $zip,
                $_.FullName,
                $entryName,
                [System.IO.Compression.CompressionLevel]::Optimal
            ) | Out-Null
        }
    } finally {
        $zip.Dispose()
    }
}

$desktopZip = Join-Path $OutDir "$desktopName.zip"
$webZip     = Join-Path $OutDir "$webName.zip"
New-CleanZip -SourceFolder $desktopStage -ZipPath $desktopZip -RootPrefix $desktopName
New-CleanZip -SourceFolder $webStage     -ZipPath $webZip     -RootPrefix $webName

# Remove temporary staging directory
Remove-Item -LiteralPath $stageRoot -Recurse -Force

# Emit SHA256SUMS.txt
$hashTargets = @(
    @{ Path = $desktopZip; Label = (Split-Path -Leaf $desktopZip) },
    @{ Path = $webZip;     Label = (Split-Path -Leaf $webZip) },
    @{ Path = $exePath;    Label = "tokentool.exe" }
)
$sumLines = foreach ($item in $hashTargets) {
    $h = (Get-FileHash -LiteralPath $item.Path -Algorithm SHA256).Hash.ToLowerInvariant()
    "$h  $($item.Label)"
}
$sumsPath = Join-Path $OutDir "SHA256SUMS.txt"
[System.IO.File]::WriteAllText($sumsPath, (($sumLines -join "`n") + "`n"), (New-Object System.Text.UTF8Encoding($false)))

Write-Host "`nRelease artifacts ready in: $OutDir" -ForegroundColor Green
Get-ChildItem -LiteralPath $OutDir -File | Sort-Object Name | Format-Table Name, @{N='SizeMB';E={[math]::Round($_.Length/1MB,2)}} -AutoSize
Write-Host "SHA256SUMS.txt:" -ForegroundColor Cyan
Get-Content -LiteralPath $sumsPath
