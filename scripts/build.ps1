<#
.SYNOPSIS
  Test, build, and bundle a Windows production release of Velt (NSIS installer, standard .zip, and/or portable .exe).
.EXAMPLE
  .\scripts\build.ps1
  .\scripts\build.ps1 -NoBundle
  .\scripts\build.ps1 -NoBundle -Portable
  .\scripts\build.ps1 -Bundles nsis
  .\scripts\build.ps1 -Bundles zip
  .\scripts\build.ps1 -Bundles portable
  .\scripts\build.ps1 -SkipTests
#>
[CmdletBinding()]
param(
    [switch]$SkipTests,
    [switch]$NoBundle,
    [switch]$Zip,
    [switch]$NoZip,
    [switch]$Portable,
    [switch]$NoPortable,
    [string]$Bundles = '',
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$ExtraArgs = @()
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RootDir = Split-Path -Parent $PSScriptRoot
Push-Location $RootDir
try {
    foreach ($cmd in @('cargo', 'node', 'npm')) {
        if (-not (Get-Command $cmd -ErrorAction SilentlyContinue)) {
            throw "Missing required command: $cmd"
        }
    }

    if (-not (Test-Path -LiteralPath (Join-Path $RootDir 'node_modules') -PathType Container)) {
        Write-Host '[velt] Installing frontend dependencies (npm ci)...'
        npm ci
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }

    $tauriCli = Join-Path (Join-Path (Join-Path (Join-Path $RootDir 'node_modules') '@tauri-apps') 'cli') 'tauri.js'
    if (-not (Test-Path -LiteralPath $tauriCli -PathType Leaf)) {
        throw "Tauri CLI not found at $tauriCli. Run 'npm ci' first."
    }

    if (-not $SkipTests) {
        Write-Host '[velt] Running velt-core tests...'
        cargo test --locked -p velt-core
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }

    Write-Host '[velt] Running TypeScript typecheck...'
    npm run typecheck
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    $tauriConf = Join-Path (Join-Path $RootDir 'src-tauri') 'tauri.conf.json'
    $version = (Get-Content -LiteralPath $tauriConf -Raw | ConvertFrom-Json).version.Trim().TrimStart('v')
    if ([string]::IsNullOrWhiteSpace($version)) {
        throw 'Could not determine release version from src-tauri/tauri.conf.json.'
    }

    function Build-PortableExecutable {
        param(
            [Parameter(Mandatory = $true)]
            [string]$Destination
        )
        Write-Host '[velt] Building standalone Windows portable executable (features: portable)...'
        & node $tauriCli build --no-bundle --features portable @ExtraArgs
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

        $srcExe = Join-Path (Join-Path (Join-Path $RootDir 'target') 'release') 'velt.exe'
        if (-not (Test-Path -LiteralPath $srcExe -PathType Leaf)) {
            throw "Windows portable release binary not found: $srcExe"
        }

        $portableDir = Split-Path -Parent $Destination
        New-Item -ItemType Directory -Force -Path $portableDir | Out-Null
        Copy-Item -LiteralPath $srcExe -Destination $Destination -Force
    }

    $portableBundleDir = Join-Path (Join-Path (Join-Path (Join-Path $RootDir 'target') 'release') 'bundle') 'portable'
    $portableTargetPath = Join-Path $portableBundleDir "velt_${version}_windows_amd64_portable.exe"

    $buildZip = $false
    $buildPortable = $false
    if ($NoBundle) {
        $buildZip = [bool]$Zip
        $buildPortable = [bool]$Portable -and (-not $NoPortable)

        if ((-not $buildPortable) -or $buildZip) {
            Write-Host '[velt] Building optimized Velt binary (no installer bundle)...'
            & node $tauriCli build --no-bundle @ExtraArgs
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
            $exePath = Join-Path (Join-Path (Join-Path $RootDir 'target') 'release') 'velt.exe'
            Write-Host "[velt] Binary ready: $exePath"
            if ($buildZip) {
                $zipPath = & (Join-Path $PSScriptRoot 'package-zip.ps1')
                if ($LASTEXITCODE) { exit $LASTEXITCODE }
                Write-Host "[velt] Portable zip: $zipPath"
            }
        }
        if ($buildPortable) {
            Build-PortableExecutable -Destination $portableTargetPath
            Write-Host "[velt] Portable exe: $portableTargetPath"
        }
        return
    }

    if ([string]::IsNullOrWhiteSpace($Bundles)) {
        $Bundles = 'nsis'
        $buildZip = -not $NoZip
        $buildPortable = -not $NoPortable
    }
    else {
        if ($Zip) { $buildZip = $true }
        if ($Portable) { $buildPortable = $true }
    }

    $tauriBundles = @()
    foreach ($entry in $Bundles.Split(',')) {
        $trimmed = $entry.Trim().ToLowerInvariant()
        if ($trimmed -eq 'zip') {
            $buildZip = $true
        }
        elseif ($trimmed -eq 'portable' -or $trimmed -eq 'portable-exe') {
            $buildPortable = $true
        }
        elseif (-not [string]::IsNullOrWhiteSpace($trimmed)) {
            $tauriBundles += $trimmed
        }
    }
    if ($NoZip) {
        $buildZip = $false
    }
    if ($NoPortable) {
        $buildPortable = $false
    }

    # Build and package standard artifacts (NSIS / .zip) BEFORE compiling the portable feature
    # flavor so `target\release\velt.exe` packaged into `.zip` remains standard for `install.ps1`.
    if ($tauriBundles.Count -gt 0) {
        $bundlesCsv = ($tauriBundles -join ',')
        Write-Host "[velt] Building Windows release package (bundles: $bundlesCsv)..."
        & node $tauriCli build --bundles $bundlesCsv @ExtraArgs
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }
    elseif ($buildZip) {
        Write-Host '[velt] Building optimized Velt binary for .zip packaging...'
        & node $tauriCli build --no-bundle @ExtraArgs
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }

    $zipPath = ''
    if ($buildZip) {
        Write-Host '[velt] Packaging Windows .zip archive...'
        $zipPath = & (Join-Path $PSScriptRoot 'package-zip.ps1')
        if ($LASTEXITCODE) { exit $LASTEXITCODE }
    }

    $portableExePath = ''
    if ($buildPortable) {
        Build-PortableExecutable -Destination $portableTargetPath
        $portableExePath = $portableTargetPath
    }

    Write-Host '[velt] Release build complete.' -ForegroundColor Green
    $nsisDir = Join-Path (Join-Path (Join-Path (Join-Path $RootDir 'target') 'release') 'bundle') 'nsis'
    if ($tauriBundles -contains 'nsis' -and (Test-Path -LiteralPath $nsisDir -PathType Container)) {
        $nsisFile = Get-ChildItem -Path $nsisDir -Filter '*.exe' -File | Sort-Object LastWriteTime -Descending | Select-Object -First 1
        if ($nsisFile) {
            Write-Host "[velt] NSIS installer: $($nsisFile.FullName)"
        }
    }
    if ($zipPath) {
        Write-Host "[velt] Release zip:    $zipPath"
    }
    if ($portableExePath) {
        Write-Host "[velt] Portable exe:   $portableExePath"
    }
}
finally {
    Pop-Location
}
