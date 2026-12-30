# This installs a real per-user package. Only run on a fresh, hosted CI runner.
[CmdletBinding()]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows') {
    throw 'This installation check requires a disposable Windows GitHub runner.'
}
$base = "velt_$($env:VELT_VERSION)_windows_amd64"
$assets = Join-Path $PSScriptRoot '..\release-assets'
$stage = Join-Path $env:RUNNER_TEMP "velt-check-$([guid]::NewGuid())"
$installed = Join-Path $env:LOCALAPPDATA 'Velt'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Velt.lnk'
if ((Test-Path -LiteralPath $installed) -or (Test-Path -LiteralPath $shortcut)) {
    throw 'A Velt installation already exists.'
}

function Invoke-VeltPackageCheck([string]$Path, [string[]]$Options) {
    $process = Start-Process -FilePath $Path -ArgumentList $Options -PassThru
    if (-not $process.WaitForExit(90000) -or $process.ExitCode -ne 0) {
        throw "Package command failed at $Path"
    }
}

Expand-Archive -LiteralPath "$assets\$base.zip" -DestinationPath $stage
$standard = "$stage\$base\velt.exe"
$standardHash = (Get-FileHash -LiteralPath $standard).Hash
Expand-Archive -LiteralPath "$assets\$($base)_gpui.zip" -DestinationPath $stage
$compat = "$stage\$($base)_gpui\velt-gpui.exe"
foreach ($file in @($compat, "$assets\$($base)_gpui.exe")) {
    if ((Get-FileHash -LiteralPath $file).Hash -ne $standardHash) {
        throw 'Standard and compatibility packages must contain the same native executable'
    }
    Invoke-VeltPackageCheck $file @('--quit')
}
Invoke-VeltPackageCheck $standard @('--quit')
if (Test-Path "$stage\$base\velt-data") { throw 'The ZIP must use the installed profile by default' }
Invoke-VeltPackageCheck $standard @('--portable', '--quit')
if (-not (Test-Path "$stage\$base\velt-data")) { throw 'Missing --portable data directory' }

$portable = Join-Path $stage 'portable-renamed.exe'
Copy-Item -LiteralPath "$assets\$($base)_portable.exe" -Destination $portable
Invoke-VeltPackageCheck $portable @('--quit')
if (-not (Test-Path "$stage\velt-data")) { throw 'Portable build did not create velt-data' }

Invoke-VeltPackageCheck "$assets\$($base)_setup.exe" @('/S')
if ((Get-FileHash "$installed\velt.exe").Hash -ne $standardHash) {
    throw 'Installer and ZIP executables differ'
}
if (-not (Test-Path -LiteralPath $shortcut)) { throw 'Missing Start Menu shortcut' }
Invoke-VeltPackageCheck "$installed\velt.exe" @('--quit')
# _?= must be last and unquoted. Run in place to wait for the actual uninstall.
Invoke-VeltPackageCheck "$installed\uninstall.exe" @('/S', "_?=$installed")
if ((Test-Path "$installed\velt.exe") -or (Test-Path -LiteralPath $shortcut)) {
    throw 'Uninstall left the executable or Start Menu shortcut behind'
}
