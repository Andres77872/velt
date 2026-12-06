<#
.SYNOPSIS
  Build Velt (frontend + Rust Tauri binary) and run it in development mode on Windows.
.EXAMPLE
  .\scripts\dev.ps1
  .\scripts\dev.ps1 --no-watch
#>
[CmdletBinding()]
param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$TauriArgs = @()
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

    Write-Host '[velt] Building frontend (TypeScript + Vite)...'
    npm run build
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    Write-Host '[velt] Building and launching Velt in dev mode...'
    & node $tauriCli dev @TauriArgs
    exit $LASTEXITCODE
}
finally {
    Pop-Location
}
