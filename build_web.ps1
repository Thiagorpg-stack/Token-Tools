<#
.SYNOPSIS
    Build, check, or serve the Browser WebAssembly edition of TokenTool alongside the Native Desktop build.

.DESCRIPTION
    Configures Rust's bundled LLVM toolchain (rust-lld.exe) for Windows GNU host build scripts/proc-macros
    while targeting wasm32-unknown-unknown — requiring zero MSVC or external MinGW installations.

.EXAMPLE
    .\build_web.ps1 serve-dist -Open # Instant local launch of prebuilt dist-web\ (no recompile)
    .\build_web.ps1 serve            # Live-reloading dev server at http://127.0.0.1:8080
    .\build_web.ps1 serve-release    # Serve optimized release WASM locally at http://127.0.0.1:8080
    .\build_web.ps1 build            # Build static release bundle into .\dist-web\ (portable ./ URLs)
    .\build_web.ps1 check            # Fast cargo check for wasm32-unknown-unknown
    .\build_web.ps1 clippy           # Clippy lint gate (-D warnings) for wasm32-unknown-unknown
#>

param(
    [ValidateSet("serve-dist", "serve", "serve-release", "build", "build-debug", "check", "clippy")]
    [string]$Mode = "serve-dist",
    [int]$Port = 8080,
    [switch]$Open
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$AppDir   = Join-Path $RepoRoot "crates\tokentool-app"
$ToolsDir = Join-Path $RepoRoot ".tools"
$CargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
$RustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE ".rustup" }
$CargoBin = Join-Path $CargoHome "bin"
$RustcExe = Join-Path $CargoBin "rustc.exe"
$TcRoot   = $null
if (Test-Path $RustcExe) {
    $sysroot = (& $RustcExe +stable-x86_64-pc-windows-gnu --print sysroot 2>$null | Out-String).Trim()
    if ($LASTEXITCODE -eq 0 -and $sysroot -and (Test-Path $sysroot)) {
        $TcRoot = $sysroot
    }
}
if (-not $TcRoot) {
    $TcRoot = Join-Path $RustupHome "toolchains\stable-x86_64-pc-windows-gnu"
}
$TcBin    = Join-Path $TcRoot "bin"
$TcLibBin = Join-Path $TcRoot "lib\rustlib\x86_64-pc-windows-gnu\bin"
$RustLld  = Join-Path $TcLibBin "rust-lld.exe"

$env:PATH = "$ToolsDir;$TcLibBin;$TcBin;$CargoBin;$env:PATH"

# Use rust-lld.exe directly for Windows GNU host build scripts/proc-macros during wasm32 cross-builds,
# and clear native ld.lld-specific RUSTFLAGS so Cargo does not pass incompatible flags.
if (Test-Path $RustLld) {
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = $RustLld
}
Remove-Item Env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS -ErrorAction SilentlyContinue

# Verify wasm32 target is installed
$rustupExe = Join-Path $CargoBin "rustup.exe"
if (Test-Path $rustupExe) {
    $installed = & $rustupExe target list --installed
    if (-not ($installed -contains "wasm32-unknown-unknown")) {
        Write-Host "Installing wasm32-unknown-unknown target..." -ForegroundColor Cyan
        & $rustupExe target add wasm32-unknown-unknown
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }
}

if ($Mode -eq "serve-dist") {
    $distDir = Join-Path $RepoRoot "dist-web"
    $indexHtml = Join-Path $distDir "index.html"
    if (-not (Test-Path $indexHtml)) {
        Write-Host "dist-web/ not built yet — running initial release build..." -ForegroundColor Yellow
        & $MyInvocation.MyCommand.Path -Mode build
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }
    $url = "http://127.0.0.1:$Port/"
    Write-Host "Serving TokenTool Browser from $distDir at $url" -ForegroundColor Green
    Write-Host "Press Ctrl+C to stop the local server." -ForegroundColor DarkGray
    if ($Open) {
        Start-Job -ScriptBlock { param($u) Start-Sleep -Milliseconds 600; Start-Process $u } -ArgumentList $url | Out-Null
    }
    $py = Get-Command python -ErrorAction SilentlyContinue
    if ($py) {
        $pyCode = "import sys, http.server, functools, mimetypes; mimetypes.add_type('application/wasm', '.wasm'); mimetypes.add_type('application/javascript', '.mjs'); mimetypes.add_type('application/octet-stream', '.onnx'); h = functools.partial(http.server.SimpleHTTPRequestHandler, directory=sys.argv[1]); http.server.ThreadingHTTPServer(('127.0.0.1', int(sys.argv[2])), h).serve_forever()"
        & $py.Source -I -c $pyCode $distDir $Port
        exit $LASTEXITCODE
    }
    # Pure PowerShell HTTP fallback (zero dependencies, strictly sandboxed to $distDir)
    $distDirFull = [System.IO.Path]::GetFullPath($distDir).TrimEnd('\') + '\'
    $listener = New-Object System.Net.HttpListener
    $listener.Prefixes.Add($url)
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
                $candidate = Join-Path $distDir ($reqPath -replace '/', '\')
                $resolved = [System.IO.Path]::GetFullPath($candidate)
                $insideDist = $resolved.StartsWith($distDirFull, [System.StringComparison]::OrdinalIgnoreCase)
                if ($insideDist -and (Test-Path -LiteralPath $resolved -PathType Leaf)) {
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
    exit 0
}

if ($Mode -eq "check") {
    Push-Location $RepoRoot
    try {
        & cargo check --target wasm32-unknown-unknown --workspace
        exit $LASTEXITCODE
    } finally {
        Pop-Location
    }
}

if ($Mode -eq "clippy") {
    Push-Location $RepoRoot
    try {
        & cargo clippy --target wasm32-unknown-unknown --workspace -- -D warnings
        exit $LASTEXITCODE
    } finally {
        Pop-Location
    }
}

# Locate trunk (prefer repo-local .tools\trunk.exe, else PATH)
$trunkExe = Join-Path $ToolsDir "trunk.exe"
if (-not (Test-Path $trunkExe)) {
    $cmd = Get-Command trunk -ErrorAction SilentlyContinue
    if ($cmd) {
        $trunkExe = $cmd.Source
    } else {
        Write-Error "trunk.exe not found in '$ToolsDir' or PATH. Install Trunk (https://trunkrs.dev/) or place trunk.exe in '.tools\'."
        exit 1
    }
}

Push-Location $AppDir
try {
    switch ($Mode) {
        "serve" {
            $tArgs = @("serve", "--port", "$Port")
            if ($Open) { $tArgs += "--open" }
            Write-Host "Starting TokenTool Browser dev server at http://127.0.0.1:$Port ..." -ForegroundColor Cyan
            & $trunkExe @tArgs
        }
        "serve-release" {
            $tArgs = @("serve", "--cargo-profile", "wasm-release", "--port", "$Port")
            if ($Open) { $tArgs += "--open" }
            Write-Host "Starting TokenTool Browser (release WASM) at http://127.0.0.1:$Port ..." -ForegroundColor Cyan
            & $trunkExe @tArgs
        }
        "build" {
            Write-Host "Building optimized release WebAssembly bundle into dist-web/ ..." -ForegroundColor Cyan
            & $trunkExe build --cargo-profile wasm-release --public-url "./"
            if ($LASTEXITCODE -eq 0) {
                $distDir = Join-Path $RepoRoot "dist-web"
                $trunkLock = Join-Path $distDir ".trunk-lock"
                if (Test-Path -LiteralPath $trunkLock) { Remove-Item -LiteralPath $trunkLock -Force -ErrorAction SilentlyContinue }
                $headersContent = @"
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
                [System.IO.File]::WriteAllText((Join-Path $distDir "_headers"), ($headersContent -replace "`r`n", "`n") + "`n", (New-Object System.Text.UTF8Encoding($false)))
                $webModelsSrc = Join-Path $RepoRoot "web-models"
                if (Test-Path -LiteralPath $webModelsSrc) {
                    $webModelsDst = Join-Path $distDir "models"
                    New-Item -ItemType Directory -Force -Path $webModelsDst | Out-Null
                    Copy-Item -Path (Join-Path $webModelsSrc "*") -Destination $webModelsDst -Recurse -Force
                }
                Write-Host "`nBuilt static web bundle in: $distDir" -ForegroundColor Green
                Get-ChildItem $distDir -File | Format-Table Name, @{N='SizeKB';E={[math]::Round($_.Length/1KB,1)}} -AutoSize
            }
        }
        "build-debug" {
            Write-Host "Building debug WebAssembly bundle into dist-web/ ..." -ForegroundColor Cyan
            & $trunkExe build --public-url "./"
        }
    }
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
