# Build and run the native desktop app in debug mode.
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $options = @($args | Where-Object { $_ -notin @('--no-watch', '--') })
    & cargo run --locked -p velt -- @options
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
} finally {
    Pop-Location
}
