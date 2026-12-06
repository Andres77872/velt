# Install or upgrade Velt for the current Windows user (x64 / amd64).
# Usage:
#   irm https://raw.githubusercontent.com/Andres77872/velt/master/scripts/install.ps1 | iex

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Invoke-VeltInstall {
    $Repo = 'Andres77872/velt'
    $AppId = 'io.velt.desktop'
    $BinaryName = 'velt.exe'
    $TotalSteps = 6
    $script:StepNum = 0

    function Write-Step([string]$Message) {
        $script:StepNum++
        Write-Host ("[{0}/{1}] {2}" -f $script:StepNum, $TotalSteps, $Message) -ForegroundColor Cyan
    }

    function Write-Ok([string]$Message) {
        Write-Host ("OK: {0}" -f $Message) -ForegroundColor Green
    }

    function Write-WarnLine([string]$Message) {
        Write-Host ("warning: {0}" -f $Message) -ForegroundColor Yellow
    }

    function Write-Utf8NoBom([string]$Path, [string]$Content) {
        $enc = New-Object System.Text.UTF8Encoding($false)
        [System.IO.File]::WriteAllText($Path, $Content, $enc)
    }

    function Get-NormalizedArch {
        $arch = ''
        try {
            $arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        }
        catch {
            $arch = ''
        }
        if ([string]::IsNullOrWhiteSpace($arch)) {
            $arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
        }
        switch -Regex ($arch) {
            '^(X64|AMD64)$' { return 'amd64' }
            '^(Arm64|ARM64)$' {
                throw 'Windows builds currently target x64 (amd64). Windows ARM64 is not yet packaged.'
            }
            default {
                throw "Unsupported Windows architecture: $arch (expected x64 / amd64)."
            }
        }
    }

    function Get-RequestHeaders {
        $headers = @{ 'User-Agent' = 'velt-installer-windows' }
        if ($env:GITHUB_TOKEN) {
            $headers['Authorization'] = "Bearer $($env:GITHUB_TOKEN)"
        }
        return $headers
    }

    function Extract-SemVer([string]$Text) {
        if ([string]::IsNullOrWhiteSpace($Text)) { return '' }
        $m = [regex]::Match($Text, '(?:^|[^0-9A-Za-z])v?([0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?)')
        if ($m.Success) { return $m.Groups[1].Value }
        return ''
    }

    function Compare-SemVer([string]$A, [string]$B) {
        function Split-Ver([string]$V) {
            $clean = ($V -replace '^v', '') -replace '\+.*$', ''
            $pre = ''
            $idx = $clean.IndexOf('-')
            if ($idx -ge 0) {
                $pre = $clean.Substring($idx + 1)
                $clean = $clean.Substring(0, $idx)
            }
            $parts = $clean.Split('.')
            return @{
                Major = if ($parts.Count -ge 1) { [int]$parts[0] } else { 0 }
                Minor = if ($parts.Count -ge 2) { [int]$parts[1] } else { 0 }
                Patch = if ($parts.Count -ge 3) { [int]$parts[2] } else { 0 }
                Pre   = $pre
            }
        }

        $va = Split-Ver $A
        $vb = Split-Ver $B
        foreach ($k in @('Major', 'Minor', 'Patch')) {
            if ($va[$k] -ne $vb[$k]) {
                if ($va[$k] -gt $vb[$k]) { return 1 } else { return -1 }
            }
        }
        if ($va.Pre -eq '' -and $vb.Pre -eq '') { return 0 }
        if ($va.Pre -eq '') { return 1 }
        if ($vb.Pre -eq '') { return -1 }

        $pa = $va.Pre.Split('.')
        $pb = $vb.Pre.Split('.')
        $lim = [Math]::Min($pa.Count, $pb.Count)
        for ($i = 0; $i -lt $lim; $i++) {
            if ($pa[$i] -eq $pb[$i]) { continue }
            $aNum = $pa[$i] -match '^[0-9]+$'
            $bNum = $pb[$i] -match '^[0-9]+$'
            if ($aNum -and $bNum) {
                if ([long]$pa[$i] -gt [long]$pb[$i]) { return 1 } else { return -1 }
            }
            elseif ($aNum) { return -1 }
            elseif ($bNum) { return 1 }
            else {
                $cmp = [string]::CompareOrdinal($pa[$i], $pb[$i])
                if ($cmp -gt 0) { return 1 } else { return -1 }
            }
        }
        if ($pa.Count -eq $pb.Count) { return 0 }
        if ($pa.Count -gt $pb.Count) { return 1 } else { return -1 }
    }

    function Get-LatestTag {
        $headers = Get-RequestHeaders
        $apiUrl = "https://api.github.com/repos/$Repo/releases/latest"
        try {
            $resp = Invoke-RestMethod -Uri $apiUrl -Headers $headers -TimeoutSec 30
            if ($resp -and $resp.tag_name) {
                return [string]$resp.tag_name
            }
        }
        catch {
            # Fall back to redirect resolution below (avoids unauthenticated API rate limits).
        }

        try {
            $req = [System.Net.HttpWebRequest]::Create("https://github.com/$Repo/releases/latest")
            $req.Method = 'HEAD'
            $req.AllowAutoRedirect = $true
            $req.UserAgent = 'velt-installer-windows'
            $req.Timeout = 30000
            $res = $req.GetResponse()
            try {
                $finalUri = $res.ResponseUri.AbsoluteUri
                $m = [regex]::Match($finalUri, '/releases/tag/([^/?#]+)')
                if ($m.Success) { return $m.Groups[1].Value }
            }
            finally {
                $res.Close()
            }
        }
        catch {
            # Handled below.
        }

        $hint = if (-not $env:GITHUB_TOKEN) { ' If this is GitHub API rate limiting, set $env:GITHUB_TOKEN and retry.' } else { '' }
        throw "Could not determine the latest Velt release from GitHub ($Repo).$hint"
    }

    function Get-Sha256Lower([string]$Path) {
        return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
    }

    function Get-VersionStampPath {
        return Join-Path (Join-Path $env:LOCALAPPDATA $AppId) '.installed-version'
    }

    function Read-InstalledVersion([string]$BinaryPath) {
        if (-not (Test-Path -LiteralPath $BinaryPath -PathType Leaf)) {
            return ''
        }

        $stampPath = Get-VersionStampPath
        if (Test-Path -LiteralPath $stampPath -PathType Leaf) {
            try {
                $line = (Get-Content -LiteralPath $stampPath -TotalCount 1 -ErrorAction Stop).Trim()
                $parts = $line -split '\s+'
                if ($parts.Count -ge 2) {
                    $recordedVer = Extract-SemVer $parts[0]
                    $recordedHash = $parts[1].ToLowerInvariant()
                    $actualHash = Get-Sha256Lower $BinaryPath
                    if ($recordedVer -and $actualHash -eq $recordedHash) {
                        return $recordedVer
                    }
                }
            }
            catch {
                # Fall back to PE version metadata.
            }
        }

        try {
            $vi = (Get-Item -LiteralPath $BinaryPath).VersionInfo
            foreach ($cand in @($vi.ProductVersion, $vi.FileVersion)) {
                $ver = Extract-SemVer ([string]$cand)
                if ($ver) { return $ver }
            }
        }
        catch {
            # Ignore unreadable version info.
        }
        return ''
    }

    function Write-VersionStamp([string]$BinaryPath, [string]$Version) {
        try {
            $stampPath = Get-VersionStampPath
            $stampDir = Split-Path -Parent $stampPath
            New-Item -ItemType Directory -Force -Path $stampDir | Out-Null
            $hash = Get-Sha256Lower $BinaryPath
            Write-Utf8NoBom $stampPath "$Version $hash`n"
        }
        catch {
            # Non-fatal.
        }
    }

    function Ensure-StartMenuShortcut([string]$BinaryPath, [string]$InstallDir) {
        try {
            $programsDir = Join-Path (Join-Path (Join-Path $env:APPDATA 'Microsoft') 'Windows') 'Start Menu'
            $programsDir = Join-Path $programsDir 'Programs'
            New-Item -ItemType Directory -Force -Path $programsDir | Out-Null
            $shortcutPath = Join-Path $programsDir 'Velt.lnk'
            $shell = New-Object -ComObject WScript.Shell
            $lnk = $shell.CreateShortcut($shortcutPath)
            $lnk.TargetPath = $BinaryPath
            $lnk.WorkingDirectory = $InstallDir
            $lnk.IconLocation = "$BinaryPath,0"
            $lnk.Description = 'Keyboard-first desktop assistant'
            $lnk.Save()
            Write-Ok "Start Menu shortcut: $shortcutPath"
        }
        catch {
            Write-WarnLine "Could not create Start Menu shortcut: $($_.Exception.Message)"
        }
    }

    function Ensure-UserPath([string]$Dir) {
        $normalized = $Dir.TrimEnd('\')
        $currentUserPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        $entries = @()
        if ($currentUserPath) {
            $entries = $currentUserPath.Split(';') | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
        }
        $already = $false
        foreach ($entry in $entries) {
            if ($entry.Trim().TrimEnd('\').Equals($normalized, [System.StringComparison]::OrdinalIgnoreCase)) {
                $already = $true
                break
            }
        }
        if (-not $already) {
            $nextPath = if ([string]::IsNullOrWhiteSpace($currentUserPath)) { $Dir } else { "$($currentUserPath.TrimEnd(';'));$Dir" }
            [Environment]::SetEnvironmentVariable('Path', $nextPath, 'User')
            Write-Ok "Added $Dir to your user PATH (open a new terminal if another shell does not see it yet)"
        }
        else {
            Write-Ok "PATH already configured ($Dir is on user PATH)"
        }

        $procEntries = if ($env:Path) { $env:Path.Split(';') } else { @() }
        $inProc = $false
        foreach ($entry in $procEntries) {
            if ($entry.Trim().TrimEnd('\').Equals($normalized, [System.StringComparison]::OrdinalIgnoreCase)) {
                $inProc = $true
                break
            }
        }
        if (-not $inProc) {
            $env:Path = "$Dir;$env:Path"
        }
    }

    function Format-Size([long]$Bytes) {
        if ($Bytes -ge 1048576) { return ('{0:N1} MiB' -f ($Bytes / 1048576.0)) }
        if ($Bytes -ge 1024) { return ('{0:N1} KiB' -f ($Bytes / 1024.0)) }
        return "$Bytes B"
    }

    # Enable TLS 1.2 on Windows PowerShell 5.1.
    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    }
    catch {
        # Handled by runtime defaults on PowerShell 7+.
    }

    $arch = Get-NormalizedArch

    Write-Step 'Resolving latest version'
    $tag = Get-LatestTag
    $targetVersion = Extract-SemVer $tag
    if ([string]::IsNullOrWhiteSpace($targetVersion)) {
        throw "Unexpected release tag format from GitHub: $tag"
    }
    Write-Host "Latest release:  $tag"

    if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
        throw 'LOCALAPPDATA environment variable is not set.'
    }
    $installDir = Join-Path (Join-Path $env:LOCALAPPDATA 'Programs') 'Velt'
    $binaryPath = Join-Path $installDir $BinaryName
    $hasExisting = Test-Path -LiteralPath $binaryPath -PathType Leaf
    $installedVersion = if ($hasExisting) { Read-InstalledVersion $binaryPath } else { '' }

    if ($installedVersion) {
        Write-Host "Current version: v$installedVersion"
    }
    elseif ($hasExisting) {
        Write-Host 'Current version: <unknown>'
    }
    else {
        Write-Host 'Current version: <not installed>'
    }
    Write-Host "Install path:    $binaryPath"

    if ($installedVersion) {
        $cmp = Compare-SemVer $targetVersion $installedVersion
        if ($cmp -eq 0) {
            Write-Ok "Already up to date (v$installedVersion) — nothing to do"
            return
        }
        if ($cmp -lt 0) {
            Write-Ok "Installed version (v$installedVersion) is already newer than v$targetVersion — nothing to do"
            return
        }
        Write-Host "Newer version available — upgrading v$installedVersion -> v$targetVersion"
    }

    $archiveName = "velt_${targetVersion}_windows_${arch}.zip"
    $checksumsName = "velt_${targetVersion}_checksums.txt"
    $baseUrl = "https://github.com/$Repo/releases/download/$tag"
    $archiveUrl = "$baseUrl/$archiveName"
    $checksumsUrl = "$baseUrl/$checksumsName"

    $workDir = Join-Path ([System.IO.Path]::GetTempPath()) ("velt-install-" + [System.Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $workDir | Out-Null

    $prevProgress = $ProgressPreference
    try {
        $ProgressPreference = 'SilentlyContinue'
        $headers = Get-RequestHeaders

        Write-Step "Downloading $archiveName (windows/$arch)"
        $archivePath = Join-Path $workDir $archiveName
        try {
            Invoke-WebRequest -Uri $archiveUrl -OutFile $archivePath -Headers $headers -UseBasicParsing -TimeoutSec 180
        }
        catch {
            throw "Failed to download $archiveUrl. Check available assets at https://github.com/$Repo/releases/tag/$tag ($($_.Exception.Message))"
        }
        $archiveInfo = Get-Item -LiteralPath $archivePath
        if ($archiveInfo.Length -le 0) {
            throw "Downloaded archive is empty: $archiveUrl"
        }
        Write-Host ("Downloaded {0}" -f (Format-Size $archiveInfo.Length))

        Write-Step 'Verifying SHA-256 checksum'
        $checksumsPath = Join-Path $workDir $checksumsName
        Invoke-WebRequest -Uri $checksumsUrl -OutFile $checksumsPath -Headers $headers -UseBasicParsing -TimeoutSec 60

        $expectedHash = ''
        foreach ($line in (Get-Content -LiteralPath $checksumsPath)) {
            $trimmed = $line.Trim()
            if ([string]::IsNullOrWhiteSpace($trimmed)) { continue }
            if ($trimmed -match '^([0-9A-Fa-f]{64})\s+[*./]*(.+)$') {
                $fileToken = $Matches[2].Trim()
                if ($fileToken -eq $archiveName) {
                    $expectedHash = $Matches[1].ToLowerInvariant()
                    break
                }
            }
        }
        if ([string]::IsNullOrWhiteSpace($expectedHash)) {
            throw "No checksum entry found for $archiveName in $checksumsName."
        }
        $actualHash = Get-Sha256Lower $archivePath
        if ($actualHash -ne $expectedHash) {
            throw "Checksum verification failed for $archiveName (expected $expectedHash, got $actualHash)."
        }
        Write-Ok 'Checksum verified'

        Write-Step 'Extracting archive'
        $extractDir = Join-Path $workDir 'extracted'
        Expand-Archive -LiteralPath $archivePath -DestinationPath $extractDir -Force
        $extractedExe = Get-ChildItem -Path $extractDir -Filter $BinaryName -Recurse -File | Select-Object -First 1
        if (-not $extractedExe) {
            throw "Could not find $BinaryName inside $archiveName."
        }

        Write-Step "Installing to $installDir"
        New-Item -ItemType Directory -Force -Path $installDir | Out-Null

        $backupPath = Join-Path $installDir "$BinaryName.old"
        if (Test-Path -LiteralPath $backupPath) {
            Remove-Item -LiteralPath $backupPath -Force -ErrorAction SilentlyContinue
        }

        $stagedPath = Join-Path $installDir "$BinaryName.new"
        Copy-Item -LiteralPath $extractedExe.FullName -Destination $stagedPath -Force

        $renamedRunning = $false
        if (Test-Path -LiteralPath $binaryPath -PathType Leaf) {
            try {
                Move-Item -LiteralPath $binaryPath -Destination $backupPath -Force
                $renamedRunning = $true
            }
            catch {
                Remove-Item -LiteralPath $stagedPath -Force -ErrorAction SilentlyContinue
                throw "Could not replace $binaryPath. Quit Velt from the system tray and re-run this installer."
            }
        }

        try {
            Move-Item -LiteralPath $stagedPath -Destination $binaryPath -Force
        }
        catch {
            if ($renamedRunning -and (Test-Path -LiteralPath $backupPath) -and -not (Test-Path -LiteralPath $binaryPath)) {
                Move-Item -LiteralPath $backupPath -Destination $binaryPath -Force -ErrorAction SilentlyContinue
            }
            Remove-Item -LiteralPath $stagedPath -Force -ErrorAction SilentlyContinue
            throw "Failed to move new $BinaryName into place: $($_.Exception.Message)"
        }

        if ($renamedRunning) {
            Remove-Item -LiteralPath $backupPath -Force -ErrorAction SilentlyContinue
        }

        Write-VersionStamp $binaryPath $targetVersion
        Write-Ok "Installed: $binaryPath"
        Ensure-StartMenuShortcut $binaryPath $installDir
        Ensure-UserPath $installDir

        Write-Step 'Done'
        if ($installedVersion) {
            Write-Ok "Upgraded v$installedVersion -> v$targetVersion"
        }
        elseif ($hasExisting) {
            Write-Ok "Upgraded to v$targetVersion"
        }
        else {
            Write-Ok "Installed v$targetVersion"
        }

        $running = Get-Process -Name 'velt' -ErrorAction SilentlyContinue
        if ($running) {
            Write-Host "Velt is currently running; quit it from the system tray and reopen it to use v$targetVersion."
        }

        Write-Host ''
        Write-Host 'Note: Windows releases are currently unsigned. If Windows SmartScreen warns on first launch, click "More info" -> "Run anyway".'
        Write-Host 'Verify: velt --version'
    }
    finally {
        $ProgressPreference = $prevProgress
        if (Test-Path -LiteralPath $workDir) {
            Remove-Item -LiteralPath $workDir -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}

Invoke-VeltInstall
