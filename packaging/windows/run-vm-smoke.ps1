#Requires -Version 5.1
<#
.SYNOPSIS
    HexTk Windows 11 VM smoke, rendering-tier, and SDK verification runner (W14).
.DESCRIPTION
    Executes the HexTk unit suite, key integration suites (render_thread, regression_fixes,
    windows_parity), probes CPU GDI / Vulkan / WGL GPU backends, and compiles & runs smoke.exe
    against a prebuilt Windows SDK directory when provided.
#>
[CmdletBinding()]
param(
    [string]$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path,
    [string]$SdkDir = "",
    [switch]$SkipCargoTests
)

$ErrorActionPreference = "Stop"

function Invoke-Step {
    param([string]$Label, [scriptblock]$Action)
    Write-Host "==> $Label" -ForegroundColor Cyan
    & $Action
    if ($LASTEXITCODE -ne 0) {
        throw "Step failed ($LASTEXITCODE): $Label"
    }
}

Write-Host "HexTk Windows Parity Verification Suite" -ForegroundColor Magenta
Write-Host "  Host OS : $([System.Environment]::OSVersion.VersionString)"
Write-Host "  Repo    : $RepoRoot"
Write-Host "  Rustc   : $(rustc --version)"

if (-not $SkipCargoTests) {
    Push-Location $RepoRoot
    try {
        $env:RUSTFLAGS = "-D warnings"
        Invoke-Step "Build check (lib + tests + examples, -D warnings)" {
            cargo check --lib --tests --examples
        }

        Invoke-Step "Unit test suite (cargo test --lib)" {
            cargo test --lib -- --nocapture
        }

        foreach ($mode in @("cpu", "vulkan", "opengl")) {
            $env:HEXTK_GPU = $mode
            Invoke-Step "Integration tests in HEXTK_GPU=$mode mode" {
                cargo test --test render_thread --test regression_fixes --test windows_parity
            }
        }
        Remove-Item Env:HEXTK_GPU -ErrorAction SilentlyContinue
    } finally {
        Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
        Pop-Location
    }
}

if ($SdkDir -ne "") {
    $resolvedSdk = (Resolve-Path $SdkDir).Path
    $smokeSrc = Join-Path $resolvedSdk "smoke.rs"
    $rlib = Join-Path $resolvedSdk "libhex_toolkit.rlib"
    $deps = Join-Path $resolvedSdk "deps"
    $smokeExe = Join-Path $env:TEMP "hextk-win-smoke.exe"

    Invoke-Step "Compile smoke.rs against prebuilt Windows SDK ($resolvedSdk)" {
        rustc --edition=2024 $smokeSrc --extern "hex_toolkit=$rlib" -L "dependency=$deps" -o $smokeExe
    }
    Invoke-Step "Execute smoke.exe natively on Windows" {
        & $smokeExe
    }
    Remove-Item $smokeExe -ErrorAction SilentlyContinue
}

Write-Host "All HexTk Windows verification checks PASSED." -ForegroundColor Green
