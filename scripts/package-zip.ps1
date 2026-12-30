<#
.SYNOPSIS
  Package a portable Windows .zip release archive for Velt.
.EXAMPLE
  .\scripts\package-zip.ps1
  .\scripts\package-zip.ps1 -Arch amd64 -Version 0.1.1 -Binary target\release\velt.exe -OutDir release-assets
#>
[CmdletBinding()]
param(
    [string]$Arch = 'amd64',
    [string]$Version = '',
    [string]$Binary = '',
    [string]$OutDir = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RootDir = Split-Path -Parent $PSScriptRoot

if ([string]::IsNullOrWhiteSpace($Version)) {
    $Version = $env:VELT_VERSION
    if ([string]::IsNullOrWhiteSpace($Version)) {
        $metadata = cargo metadata --no-deps --locked --format-version 1 --manifest-path (Join-Path $RootDir 'Cargo.toml')
        if ($LASTEXITCODE) { throw 'Cargo metadata failed' }
        $Version = (($metadata | ConvertFrom-Json).packages | Where-Object name -eq 'velt').version
    }
}
$Version = $Version.Trim().TrimStart('v')
if ([string]::IsNullOrWhiteSpace($Version)) {
    throw 'Could not determine release version.'
}

if ([string]::IsNullOrWhiteSpace($Binary)) {
    $Binary = Join-Path (Join-Path (Join-Path $RootDir 'target') 'release') 'velt.exe'
}
if (-not (Test-Path -LiteralPath $Binary -PathType Leaf)) {
    throw "Windows release binary not found: $Binary"
}

if ([string]::IsNullOrWhiteSpace($OutDir)) {
    $OutDir = Join-Path (Join-Path (Join-Path (Join-Path $RootDir 'target') 'release') 'bundle') 'zip'
}
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDirFull = (Resolve-Path -LiteralPath $OutDir).Path

$StageName = "velt_${Version}_windows_${Arch}"
$TmpRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("velt-zip-" + [System.Guid]::NewGuid().ToString('N'))
$StageDir = Join-Path $TmpRoot $StageName

try {
    New-Item -ItemType Directory -Force -Path $StageDir | Out-Null
    Copy-Item -LiteralPath $Binary -Destination (Join-Path $StageDir 'velt.exe')

    Copy-Item -LiteralPath (Join-Path $RootDir 'native/fonts/OFL.txt') -Destination $StageDir
    $Readme = Join-Path $RootDir 'README.md'
    if (Test-Path -LiteralPath $Readme -PathType Leaf) {
        Copy-Item -LiteralPath $Readme -Destination (Join-Path $StageDir 'README.md')
    }

    Get-ChildItem -Path $RootDir -Filter 'LICENSE*' -File -ErrorAction SilentlyContinue | ForEach-Object {
        Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $StageDir $_.Name)
    }

    $ArchivePath = Join-Path $OutDirFull "${StageName}.zip"
    if (Test-Path -LiteralPath $ArchivePath) {
        Remove-Item -LiteralPath $ArchivePath -Force
    }

    Add-Type -AssemblyName System.IO.Compression.FileSystem
    [System.IO.Compression.ZipFile]::CreateFromDirectory(
        $TmpRoot,
        $ArchivePath,
        [System.IO.Compression.CompressionLevel]::Optimal,
        $false
    )

    Write-Output $ArchivePath
}
finally {
    if (Test-Path -LiteralPath $TmpRoot) {
        Remove-Item -LiteralPath $TmpRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
