<#
.SYNOPSIS
  Fast verification on Windows: Rust unit/integration tests, TypeScript check, Vite build, and CSP audit.
.EXAMPLE
  .\scripts\check.ps1
  .\scripts\check.ps1 -CoreOnly
#>
[CmdletBinding()]
param(
    [switch]$CoreOnly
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

    if ($CoreOnly) {
        Write-Host '[velt] Running velt-core tests...'
        cargo test --locked -p velt-core
    }
    else {
        Write-Host '[velt] Running workspace Rust tests (velt-core + velt-desktop + src-tauri)...'
        cargo test --locked --workspace
    }
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    Write-Host '[velt] Running TypeScript typecheck...'
    npm run typecheck
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    Write-Host '[velt] Building frontend bundle...'
    npm run build
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    Write-Host '[velt] Checking CSP compliance (no inline style= attributes in ui/**/*.ts)...'
    $uiDir = Join-Path $RootDir 'ui'
    $violations = Get-ChildItem -Path $uiDir -Filter '*.ts' -Recurse -File |
        Select-String -Pattern '\bstyle\s*=\s*["'']'
    if ($violations) {
        $violations | ForEach-Object { Write-Host $_.ToString() -ForegroundColor Red }
        throw "Inline style= attribute detected in ui/ (violates style-src 'self' CSP)."
    }

    Write-Host '[velt] All checks passed.' -ForegroundColor Green
}
finally {
    Pop-Location
}
