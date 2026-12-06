<#
.SYNOPSIS
  Test, build, and bundle a Windows production release of Velt (NSIS installer and/or portable .zip).
.EXAMPLE
  .\scripts\build.ps1
  .\scripts\build.ps1 -NoBundle
  .\scripts\build.ps1 -Bundles nsis
  .\scripts\build.ps1 -Bundles zip
  .\scripts\build.ps1 -SkipTests
#>
[CmdletBinding()]
param(
    [switch]$SkipTests,
    [switch]$NoBundle,
    [switch]$Zip,
    [switch]$NoZip,
    [string]$Bundles = '',
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$ExtraArgs = @()
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RootDir = Split-Path -Parent $PSScriptRoot
Push-Location $RootDir
try {
    foreach ($cmd in @('cargo', 'npm')) {
        if (-not (Get-Command $cmd -ErrorAction SilentlyContinue)) {
            throw "Missing required command: $cmd"
        }
    }

    if (-not (Test-Path -LiteralPath (Join-Path $RootDir 'node_modules') -PathType Container)) {
        Write-Host '[velt] Installing frontend dependencies (npm ci)...'
        npm ci
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }

    if (-not $SkipTests) {
        Write-Host '[velt] Running velt-core tests...'
        cargo test --locked -p velt-core
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }

    Write-Host '[velt] Running TypeScript typecheck...'
    npm run typecheck
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    $buildZip = $false
    if ($NoBundle) {
        Write-Host '[velt] Building optimized Velt binary (no installer bundle)...'
        & npm run tauri -- build --no-bundle @ExtraArgs
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        $exePath = Join-Path (Join-Path (Join-Path $RootDir 'target') 'release') 'velt.exe'
        Write-Host "[velt] Binary ready: $exePath"
        if ($Zip) {
            $zipPath = & (Join-Path $PSScriptRoot 'package-zip.ps1')
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
            Write-Host "[velt] Portable zip: $zipPath"
        }
        return
    }

    if ([string]::IsNullOrWhiteSpace($Bundles)) {
        $Bundles = 'nsis'
        $buildZip = -not $NoZip
    }
    elseif ($Zip) {
        $buildZip = $true
    }

    $tauriBundles = @()
    foreach ($entry in $Bundles.Split(',')) {
        $trimmed = $entry.Trim().ToLowerInvariant()
        if ($trimmed -eq 'zip') {
            $buildZip = $true
        }
        elseif (-not [string]::IsNullOrWhiteSpace($trimmed)) {
            $tauriBundles += $trimmed
        }
    }
    if ($NoZip) {
        $buildZip = $false
    }

    if ($tauriBundles.Count -eq 0) {
        Write-Host '[velt] Building optimized Velt binary for portable zip packaging...'
        & npm run tauri -- build --no-bundle @ExtraArgs
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }
    else {
        $bundlesCsv = ($tauriBundles -join ',')
        Write-Host "[velt] Building Windows release package (bundles: $bundlesCsv)..."
        & npm run tauri -- build --bundles $bundlesCsv @ExtraArgs
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }

    $zipPath = ''
    if ($buildZip) {
        Write-Host '[velt] Packaging portable .zip archive...'
        $zipPath = & (Join-Path $PSScriptRoot 'package-zip.ps1')
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }

    Write-Host '[velt] Release build complete.' -ForegroundColor Green
    $nsisDir = Join-Path (Join-Path (Join-Path (Join-Path $RootDir 'target') 'release') 'bundle') 'nsis'
    if (Test-Path -LiteralPath $nsisDir -PathType Container) {
        $nsisFile = Get-ChildItem -Path $nsisDir -Filter '*.exe' -File | Sort-Object LastWriteTime -Descending | Select-Object -First 1
        if ($nsisFile) {
            Write-Host "[velt] NSIS installer: $($nsisFile.FullName)"
        }
    }
    if ($zipPath) {
        Write-Host "[velt] Portable zip:   $zipPath"
    }
}
finally {
    Pop-Location
}
