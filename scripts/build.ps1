# Build the native per-user installer, ZIP and portable executable on Windows.
# Examples: .\scripts\build.ps1 -SkipTests -Bundles nsis,zip
#           .\scripts\build.ps1 -NoBundle -Portable
[CmdletBinding()]
param(
    [switch]$SkipTests, [switch]$NoBundle,
    [switch]$Zip, [switch]$NoZip, [switch]$Portable, [switch]$NoPortable,
    [string[]]$Bundles = @(),
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$ExtraArgs = @()
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $kinds = @()
    if (-not $NoBundle) {
        if (-not $Bundles -or $Bundles -contains 'all') {
            $kinds = @('nsis', 'zip', 'portable')
        } else {
            $kinds = @(($Bundles -join ',').Split(',') | ForEach-Object {
                $_.Trim().ToLowerInvariant() -replace '^portable-exe$', 'portable'
            })
        }
    }
    if ($Zip) { $kinds += 'zip' }
    if ($Portable) { $kinds += 'portable' }
    if ($NoZip) { $kinds = @($kinds | Where-Object { $_ -ne 'zip' }) }
    if ($NoPortable) { $kinds = @($kinds | Where-Object { $_ -ne 'portable' }) }
    if ($kinds | Where-Object { $_ -notin @('nsis','zip','portable') }) {
        throw 'Use -Bundles nsis,zip,portable'
    }
    if (-not $env:GPUI_FXC_PATH) {
        $fxc = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\fxc.exe" -File |
            Sort-Object FullName -Descending | Select-Object -First 1
        if ($fxc) { $env:GPUI_FXC_PATH = $fxc.FullName }
    }
    if (-not $SkipTests) {
        & "$PSScriptRoot\check.ps1"
        if ($LASTEXITCODE) { exit $LASTEXITCODE }
    }
    $options = @()
    if ($kinds -contains 'portable') {
        cargo build --locked --release -p velt --features portable @ExtraArgs
        if ($LASTEXITCODE) { exit $LASTEXITCODE }
        Copy-Item target\release\velt.exe target\release\velt-portable.exe -Force
        $options += @('--portable', 'target\release\velt-portable.exe')
    }
    # Leave target/release/velt.exe as the standard build even when making both variants.
    cargo build --locked --release -p velt @ExtraArgs
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
    if ($kinds) {
        $version = $env:VELT_VERSION
        if (-not $version) {
            $packages = (cargo metadata --no-deps --locked --format-version 1 | ConvertFrom-Json).packages
            if ($LASTEXITCODE) { exit $LASTEXITCODE }
            $version = ($packages | Where-Object name -eq 'velt').version
        }
        $formats = ($kinds -join ',')
        python -B scripts/release-assets.py package --local --platform windows_amd64 `
            --version $version --binary target/release/velt.exe --bundles $formats `
            --out target/release/bundle @options
        if ($LASTEXITCODE) { exit $LASTEXITCODE }
        Write-Host '[velt] Bundles ready in target\release\bundle'
    }
} finally {
    Pop-Location
}
