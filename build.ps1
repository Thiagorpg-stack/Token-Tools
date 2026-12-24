# Helper wrapper for building, testing, and running tokentool-rs on Windows GNU
# using Rust's bundled LLVM toolchain (llvm-ar as dlltool + gcc-ld/ld.lld)
# without requiring external MinGW/MSYS2 or MSVC installations.
# Usage examples:
#   .\build.ps1 test --workspace
#   .\build.ps1 build --release
#   .\build.ps1 run --release -- render --help

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
$CargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
$TcRoot = Join-Path $env:USERPROFILE ".rustup\toolchains\stable-x86_64-pc-windows-gnu"
$TcBin = Join-Path $TcRoot "bin"
$TcLibBin = Join-Path $TcRoot "lib\rustlib\x86_64-pc-windows-gnu\bin"
$LdLld = Join-Path $TcLibBin "gcc-ld\ld.lld.exe"
$ToolsDir = Join-Path $RepoRoot ".tools"
$DllTool = Join-Path $ToolsDir "dlltool.exe"

if (-not (Test-Path $DllTool)) {
    $LlvmAr = Join-Path $TcLibBin "llvm-ar.exe"
    if (Test-Path $LlvmAr) {
        New-Item -ItemType Directory -Force -Path $ToolsDir | Out-Null
        Copy-Item $LlvmAr $DllTool -Force
    }
}

$env:PATH = "$ToolsDir;$TcLibBin;$TcBin;$CargoBin;$env:PATH"
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = $LdLld
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS = "-C linker-flavor=ld"

Push-Location $RepoRoot
try {
    & cargo @args
    exit $LASTEXITCODE
} finally {
    Pop-Location
}
