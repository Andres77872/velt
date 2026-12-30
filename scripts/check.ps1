# Verify the native desktop workspace or only the core library.
[CmdletBinding()]
param([switch]$CoreOnly)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    if ($CoreOnly) {
        cargo test --locked -p velt-core
    } else {
        cargo test --locked --workspace
        if ($LASTEXITCODE) { exit $LASTEXITCODE }
        cargo test --locked -p velt --features portable
    }
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
} finally {
    Pop-Location
}
