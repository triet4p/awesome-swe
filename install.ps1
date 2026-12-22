<#
.SYNOPSIS
    Installs aw-swe 1.0.3 (pinned portable zip) on Windows x64.

.DESCRIPTION
    Downloads aw-swe-cli-<Version>.zip and its .sha256 file, verifies the
    SHA-256 checksum before extracting anything, extracts to a temporary
    staging directory, and runs the staged aw-swe.exe --help as a smoke
    check. Only after all preflight steps pass does it copy the payload to
    -InstallDir, update the user PATH, and add an idempotent marker block
    to the PowerShell profile defining the aw-swe function.

    A checksum mismatch, a corrupt archive, a missing aw-swe.exe at the
    archive root, or a failed smoke check aborts before InstallDir, PATH,
    or the profile are touched. Failures after the commit phase begins are
    rolled back (install directory, profile content, and PATH value are
    restored to their pre-install state).

    With -WhatIf the installer prints the plan and makes no changes to
    InstallDir, PATH, or the profile (temporary staging is removed).

.PARAMETER Version
    Release version to install. Default: 1.0.3. A leading "v" is accepted
    and stripped (for example -Version v1.0.3 installs 1.0.3).

.PARAMETER InstallDir
    Directory the payload is copied to; aw-swe.exe sits at its root.
    Default: %LOCALAPPDATA%\Programs\aw-swe.

.PARAMETER BaseUrl
    Release asset location: an http(s) URL, a file:// URL, or a local
    directory holding aw-swe-cli-<Version>.zip and its .sha256 file.
    Default: https://github.com/triet4p/awesome-swe/releases/download/v<Version>.

.PARAMETER ProfilePath
    PowerShell profile file that receives the aw-swe function block. The
    file's parent directory is created when needed, and the pre-existing
    profile is backed up to <ProfilePath>.bak before its first edit.
    Default: $PROFILE (current user, current host).

.PARAMETER PathKey
    Registry key whose Path value receives -InstallDir (added once,
    case-insensitively). Default: HKCU:\Environment.

.PARAMETER WhatIf
    Print what would change without changing InstallDir, PATH, or the
    profile. Provided by CmdletBinding SupportsShouldProcess.

.EXAMPLE
    .\install.ps1
    Installs the default version 1.0.3 from the GitHub release.

.EXAMPLE
    .\install.ps1 -Version 1.0.3 -WhatIf
    Shows the install plan without changing anything.

.EXAMPLE
    .\install.ps1 -BaseUrl C:\ReleaseAssets -InstallDir C:\Tools\aw-swe
    Installs from a local directory (useful for pre-release testing).

.NOTES
    Uninstall manually:
      1. Delete the install directory (default %LOCALAPPDATA%\Programs\aw-swe).
      2. Remove that directory's entry from the user PATH
         (HKCU\Environment, value Path).
      3. Delete the block between the "# >>> aw-swe >>>" and
         "# <<< aw-swe <<<" markers from your PowerShell profile.

    PowerShell 5.1 or newer (also works under pwsh 7).
#>
[CmdletBinding(SupportsShouldProcess = $true, ConfirmImpact = 'Medium')]
param(
    [Parameter()]
    [ValidateNotNullOrEmpty()]
    [string]$Version = '1.0.3',

    [Parameter()]
    [AllowEmptyString()]
    [string]$InstallDir = '',

    [Parameter()]
    [AllowEmptyString()]
    [string]$BaseUrl = '',

    [Parameter()]
    [AllowEmptyString()]
    [string]$ProfilePath = '',

    [Parameter()]
    [ValidateNotNullOrEmpty()]
    [string]$PathKey = 'HKCU:\Environment'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Get-AwSweNormalizedPath {
    param(
        [Parameter()]
        [AllowEmptyString()]
        [string]$Path
    )

    if ($null -eq $Path) {
        return ''
    }

    $trimmed = $Path.Trim()
    if ($trimmed.Length -gt 1) {
        $trimmed = $trimmed.TrimEnd([char[]]@('\', '/'))
    }

    return $trimmed.ToLowerInvariant()
}
function Send-AwSweEnvironmentBroadcast {
    try {
        if ($null -eq ('AwSwe.EnvironmentBroadcast' -as [type])) {
            $nativeCode = @'
using System;
using System.Runtime.InteropServices;
namespace AwSwe {
    public static class EnvironmentBroadcast {
        [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
        public static extern IntPtr SendMessageTimeout(
            IntPtr hWnd, uint Msg, UIntPtr wParam, string lParam,
            uint fuFlags, uint uTimeout, out UIntPtr lResult);
    }
}
'@
            Add-Type -TypeDefinition $nativeCode -ErrorAction Stop
        }

        $result = [UIntPtr]::Zero
        [void][AwSwe.EnvironmentBroadcast]::SendMessageTimeout(
            [IntPtr]0xFFFF, 0x001A, [UIntPtr]::Zero, 'Environment',
            0x0002, 5000, [ref]$result)
    }
    catch {
        Write-Warning "Could not broadcast the environment change; new terminals will still pick up the updated PATH. $($_.Exception.Message)"
    }
}
function Get-AwSwePathInfo {
    param(
        [Parameter(Mandatory = $true)]
        [ValidateNotNullOrEmpty()]
        [string]$KeyPath
    )

    $info = [pscustomobject]@{ Exists = $false; KeyExists = $false; Value = $null; Kind = 'ExpandString' }

    if (-not (Test-Path -LiteralPath $KeyPath)) {
        return $info
    }

    $info.KeyExists = $true
    $key = Get-Item -LiteralPath $KeyPath -ErrorAction Stop
    $names = @($key.Property)
    if ($names -notcontains 'Path') {
        return $info
    }

    $rawValue = ''
    try {
        $value = $key.GetValue('Path', $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        if ($null -ne $value) {
            $rawValue = [string]$value
        }
    }
    catch {
        $rawValue = [string]$key.GetValue('Path')
    }

    $kind = 'ExpandString'
    try {
        $kind = $key.GetValueKind('Path').ToString()
    }
    catch {
        $kind = 'ExpandString'
    }

    if ($kind -notin @('String', 'ExpandString')) {
        $kind = 'ExpandString'
    }

    $info.Exists = $true
    $info.Value = $rawValue
    $info.Kind = $kind
    return $info
}
function Set-AwSwePathValue {
    param(
        [Parameter(Mandatory = $true)]
        [ValidateNotNullOrEmpty()]
        [string]$KeyPath,

        [Parameter(Mandatory = $true)]
        [AllowEmptyString()]
        [string]$Value,

        [Parameter()]
        [AllowEmptyString()]
        [string]$Kind = 'ExpandString'
    )

    if (-not (Test-Path -LiteralPath $KeyPath)) {
        New-Item -Path $KeyPath -Force | Out-Null
    }

    $propertyKind = 'ExpandString'
    if ($Kind -in @('String', 'ExpandString')) {
        $propertyKind = $Kind
    }

    New-ItemProperty -Path $KeyPath -Name 'Path' -Value $Value `
        -PropertyType $propertyKind -Force | Out-Null
}
function Remove-AwSwePathValue {
    param(
        [Parameter(Mandatory = $true)]
        [ValidateNotNullOrEmpty()]
        [string]$KeyPath
    )

    if (-not (Test-Path -LiteralPath $KeyPath)) {
        return
    }

    $key = Get-Item -LiteralPath $KeyPath -ErrorAction Stop
    if (@($key.Property) -contains 'Path') {
        Remove-ItemProperty -Path $KeyPath -Name 'Path' -ErrorAction Stop
    }
}
function Get-AwSweSha256Hex {
    param([Parameter(Mandatory = $true)][ValidateNotNullOrEmpty()][string]$Path)
    $stream = [System.IO.File]::OpenRead($Path)
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $bytes = $sha.ComputeHash($stream)
        return ([System.BitConverter]::ToString($bytes) -replace '-', '')
    }
    finally {
        $sha.Dispose(); $stream.Dispose()
    }
}
function Copy-AwSweReleaseFile {
    param(
        [Parameter(Mandatory = $true)]
        [ValidateNotNullOrEmpty()]
        [string]$SourceBase,

        [Parameter(Mandatory = $true)]
        [ValidateNotNullOrEmpty()]
        [string]$FileName,

        [Parameter(Mandatory = $true)]
        [ValidateNotNullOrEmpty()]
        [string]$Destination
    )

    if ($SourceBase -match '^https?://') {
        $uri = $SourceBase.TrimEnd('/') + '/' + $FileName
        $request = @{ Uri = $uri; OutFile = $Destination }
        if ($PSVersionTable.PSVersion.Major -lt 6) {
            $request.UseBasicParsing = $true
        }

        try {
            Invoke-WebRequest @request -ErrorAction Stop
        }
        catch {
            throw "Failed to download '$uri': $($_.Exception.Message)"
        }
        return
    }

    if ($SourceBase -match '^[a-zA-Z][a-zA-Z0-9+.-]*://') {
        $scheme = ($SourceBase -split '://', 2)[0]
        if ($scheme -ine 'file') {
            throw "Unsupported -BaseUrl scheme '$scheme'. Use an http(s) URL, a file:// URL, or a local directory path."
        }

        $localBase = ([System.Uri]$SourceBase).LocalPath
        $sourcePath = Join-Path $localBase $FileName
    }
    else {
        $sourcePath = Join-Path $SourceBase $FileName
    }

    if (-not (Test-Path -LiteralPath $sourcePath -PathType Leaf)) {
        throw "Release file not found: '$sourcePath'. Check -BaseUrl and -Version."
    }

    Copy-Item -LiteralPath $sourcePath -Destination $Destination -Force -ErrorAction Stop
}

# ---------------------------------------------------------------------------
# Resolve defaults
# ---------------------------------------------------------------------------

if ([string]::IsNullOrWhiteSpace($Version)) {
    $Version = '1.0.3'
}
$Version = $Version.Trim()
if ($Version.Length -gt 1 -and $Version[0] -in @('v', 'V') -and [char]::IsDigit($Version[1])) {
    $Version = $Version.Substring(1)
}
if ($Version -notmatch '^[0-9A-Za-z][0-9A-Za-z._-]*$' -or $Version -match '\.\.') {
    throw "Invalid -Version '$Version'. Use a plain version such as 1.0.3."
}

if ([string]::IsNullOrWhiteSpace($InstallDir)) {
    if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
        throw 'LOCALAPPDATA is not set; pass -InstallDir explicitly.'
    }
    $InstallDir = Join-Path $env:LOCALAPPDATA 'Programs\aw-swe'
}
$InstallDir = [System.IO.Path]::GetFullPath([Environment]::ExpandEnvironmentVariables($InstallDir.Trim()))
$installRoot = [System.IO.Path]::GetPathRoot($InstallDir)
if ($InstallDir.TrimEnd([char[]]@('\', '/')) -ieq $installRoot.TrimEnd([char[]]@('\', '/'))) {
    throw "Refusing to use the drive root '$InstallDir' as -InstallDir."
}

$forbiddenDirs = @($env:USERPROFILE, $env:LOCALAPPDATA, $env:SystemRoot, $env:ProgramFiles,
    [Environment]::GetEnvironmentVariable('ProgramFiles(x86)'))
foreach ($forbiddenDir in $forbiddenDirs) {
    if (-not [string]::IsNullOrWhiteSpace($forbiddenDir)) {
        $forbiddenFull = [System.IO.Path]::GetFullPath($forbiddenDir)
        if ($InstallDir -ieq $forbiddenFull) {
            throw "Refusing to use '$InstallDir' as -InstallDir; it is a system or profile directory."
        }
    }
}

if ([string]::IsNullOrWhiteSpace($ProfilePath)) {
    $ProfilePath = $PROFILE
}
$ProfilePath = [System.IO.Path]::GetFullPath([Environment]::ExpandEnvironmentVariables($ProfilePath.Trim()))

if ([string]::IsNullOrWhiteSpace($PathKey)) {
    $PathKey = 'HKCU:\Environment'
}
$PathKey = $PathKey.Trim()
if ($PathKey -notmatch '^(HKCU|HKLM|HKCR|HKU|HKCC):\\' -and
    $PathKey -notmatch '^HKEY_(CURRENT_USER|LOCAL_MACHINE|CLASSES_ROOT|USERS|CURRENT_CONFIG)\\') {
    throw "Unsupported -PathKey '$PathKey'. Expected a registry path such as HKCU:\Environment."
}

if ([string]::IsNullOrWhiteSpace($BaseUrl)) {
    $BaseUrl = "https://github.com/triet4p/awesome-swe/releases/download/v$Version"
}
else {
    $BaseUrl = $BaseUrl.Trim()
}

$exePath = Join-Path $InstallDir 'aw-swe.exe'
$profileBackupPath = $ProfilePath + '.bak'
$zipName = "aw-swe-cli-$Version.zip"
$sha256Name = "$zipName.sha256"

# ---------------------------------------------------------------------------
# Mutable state for rollback
# ---------------------------------------------------------------------------

$stagingRoot = $null
$commitStarted = $false
$installCopied = $false
$pathWritten = $false
$profileWritten = $false
$profileBackupCreated = $false
$sessionPathOriginal = $env:Path
$installDirExisted = $false
$installBackupDir = $null
$pathInfo = $null
$pathChanged = $false
$newPathValue = $null
$profileExisted = $false
$profileOldText = ''
$profileNewText = ''
$profileChanged = $false

try {
    # PowerShell 5.1 needs TLS 1.2 enabled explicitly for downloads.
    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    }
    catch {
        Write-Warning "Could not enable TLS 1.2; downloads may fail on older systems. $($_.Exception.Message)"
    }

    # Staging/preflight writes only to a temporary directory that is removed
    # afterwards, so -WhatIf must not suppress them; restored before commit.
    $savedWhatIfPreference = $WhatIfPreference
    $WhatIfPreference = $false
    $stagingRoot = Join-Path ([System.IO.Path]::GetTempPath()) ('aw-swe-install-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $stagingRoot -Force | Out-Null
    $downloadDir = Join-Path $stagingRoot 'download'
    $extractDir = Join-Path $stagingRoot 'extract'
    New-Item -ItemType Directory -Path $downloadDir -Force | Out-Null
    New-Item -ItemType Directory -Path $extractDir -Force | Out-Null

    $zipPath = Join-Path $downloadDir $zipName
    $sha256Path = Join-Path $downloadDir $sha256Name

    Write-Host "Installing aw-swe $Version"
    Write-Host "  Source: $BaseUrl"

    # --- Preflight: download -------------------------------------------------
    Copy-AwSweReleaseFile -SourceBase $BaseUrl -FileName $zipName -Destination $zipPath
    Copy-AwSweReleaseFile -SourceBase $BaseUrl -FileName $sha256Name -Destination $sha256Path

    # --- Preflight: verify checksum before extracting anything ---------------
    $shaRaw = Get-Content -LiteralPath $sha256Path -Raw -ErrorAction Stop
    $tokens = @(("$shaRaw").Trim() -split '\s+' | Where-Object { $_ -ne '' })
    if ($tokens.Count -lt 1) { throw "Checksum file '$sha256Name' is empty; expected '<64-hex>  $zipName'." }

    $expectedHash = $tokens[0]
    if ($expectedHash -notmatch '^[0-9a-fA-F]{64}$') {
        throw "Checksum file '$sha256Name' does not start with a SHA-256 hash."
    }
    if ($tokens.Count -gt 1) {
        $listedName = $tokens[1].TrimStart('*')
        $listedLeaf = Split-Path $listedName -Leaf
        if ($listedLeaf -ine $zipName) {
            throw "Checksum file lists '$listedName' but this installer needs '$zipName'."
        }
    }

    $actualHash = Get-AwSweSha256Hex -Path $zipPath
    if ($actualHash -ine $expectedHash) {
        throw "SHA-256 mismatch for $zipName. Expected '$expectedHash', computed '$actualHash'. Aborting before any changes."
    }
    Write-Host "  Checksum verified: $actualHash"

    # --- Preflight: validate archive entries, require aw-swe.exe at root -----
    try {
        Add-Type -AssemblyName 'System.IO.Compression.FileSystem' -ErrorAction Stop
    }
    catch {
        try {
            Add-Type -AssemblyName 'System.IO.Compression' -ErrorAction Stop
        }
        catch {
            throw "Cannot load ZIP support (.NET Compression): $($_.Exception.Message)"
        }
    }

    $zip = [System.IO.Compression.ZipFile]::OpenRead($zipPath)
    $hasRootExe = $false
    try {
        $extractFull = [System.IO.Path]::GetFullPath($extractDir).TrimEnd([char[]]@('\', '/'))
        foreach ($entry in $zip.Entries) {
            $entryName = $entry.FullName
            if ([string]::IsNullOrWhiteSpace($entryName)) {
                continue
            }

            $checkName = $entryName.Replace('\', '/')
            if ($checkName.StartsWith('/') -or $checkName -eq '..' -or
                $checkName -match '^[a-zA-Z]:' -or $checkName -match '(^|/)\.\.(/|$)') {
                throw "Archive entry '$entryName' would escape the install directory; refusing to extract."
            }

            $destinationPath = [System.IO.Path]::GetFullPath((Join-Path $extractDir $entryName))
            if (-not ($destinationPath -ieq $extractFull -or
                      $destinationPath.StartsWith($extractFull + '\', [System.StringComparison]::OrdinalIgnoreCase))) {
                throw "Archive entry '$entryName' would escape the install directory; refusing to extract."
            }

            if ($checkName -ieq 'aw-swe.exe') {
                $hasRootExe = $true
            }
        }
    }
    finally {
        $zip.Dispose()
    }

    if (-not $hasRootExe) {
        throw "Archive '$zipName' does not contain aw-swe.exe at its root; refusing to install."
    }

    [System.IO.Compression.ZipFile]::ExtractToDirectory($zipPath, $extractDir)

    $stagedExe = Join-Path $extractDir 'aw-swe.exe'
    if (-not (Test-Path -LiteralPath $stagedExe -PathType Leaf)) {
        throw "Extracted archive has no aw-swe.exe at its root; refusing to install."
    }

    # --- Preflight: smoke check the staged binary ----------------------------
    Write-Host '  Running preflight smoke check (aw-swe.exe --help)...'
    & $stagedExe --help | Out-Null
    if ($LASTEXITCODE -ne 0) {
        throw "Staged aw-swe.exe --help exited with code $LASTEXITCODE; refusing to install."
    }
    $WhatIfPreference = $savedWhatIfPreference

    # --- Plan (read-only): install dir, PATH value, profile text -------------
    $installDirExisted = Test-Path -LiteralPath $InstallDir
    if ($installDirExisted -and -not (Test-Path -LiteralPath $InstallDir -PathType Container)) {
        throw "-InstallDir '$InstallDir' exists and is not a directory."
    }

    $pathInfo = Get-AwSwePathInfo -KeyPath $PathKey
    $existingPathValue = if ($pathInfo.Exists) { [string]$pathInfo.Value } else { '' }

    $existingEntries = @()
    if (-not [string]::IsNullOrEmpty($existingPathValue)) {
        $existingEntries = @($existingPathValue.Split(';'))
    }
    $installNormalized = Get-AwSweNormalizedPath $InstallDir
    $pathAlreadyPresent = $false
    foreach ($existingEntry in $existingEntries) {
        if ((Get-AwSweNormalizedPath $existingEntry) -eq $installNormalized) {
            $pathAlreadyPresent = $true
            break
        }
    }

    if ($pathAlreadyPresent) {
        $pathChanged = $false
        $newPathValue = $existingPathValue
    }
    else {
        $entryList = New-Object System.Collections.Generic.List[string]
        foreach ($existingEntry in $existingEntries) {
            $entryList.Add($existingEntry.Trim())
        }
        while ($entryList.Count -gt 0 -and $entryList[$entryList.Count - 1] -eq '') {
            $entryList.RemoveAt($entryList.Count - 1)
        }
        $entryList.Add($InstallDir)
        $newPathValue = ($entryList -join ';')
        $pathChanged = $true
    }

    $profileExisted = Test-Path -LiteralPath $ProfilePath -PathType Leaf
    if (Test-Path -LiteralPath $ProfilePath -PathType Container) {
        throw "-ProfilePath '$ProfilePath' is a directory."
    }
    if ($profileExisted) {
        $rawProfile = Get-Content -LiteralPath $ProfilePath -Raw -ErrorAction Stop
        if ($null -ne $rawProfile) {
            $profileOldText = [string]$rawProfile
        }
    }

    $exeEscaped = $exePath.Replace("'", "''")
    $profileBlock = "# >>> aw-swe >>>`r`nfunction aw-swe { & '$exeEscaped' @args }`r`n# <<< aw-swe <<<"
    $markerPattern = '(?ms)^[ \t]*# >>> aw-swe >>>[^\r\n]*\r?\n.*?^[ \t]*# <<< aw-swe <<<[^\r\n]*(?:\r?\n)?'

    $strippedProfile = $profileOldText
    if ($profileOldText -match '# >>> aw-swe >>>') {
        $strippedProfile = [regex]::Replace($profileOldText, $markerPattern, '')
        if ($strippedProfile -match '# >>> aw-swe >>>' -or $strippedProfile -match '# <<< aw-swe <<<') {
            throw "Profile '$ProfilePath' contains a malformed aw-swe block (unbalanced markers). Fix or remove those marker lines, then re-run."
        }
    }
    elseif ($profileOldText -match '# <<< aw-swe <<<') {
        throw "Profile '$ProfilePath' contains a malformed aw-swe block (end marker without a start marker). Fix or remove that line, then re-run."
    }

    $profileBody = $strippedProfile.TrimEnd([char[]]@("`r", "`n", ' ', "`t"))
    if ([string]::IsNullOrWhiteSpace($profileBody)) {
        $profileNewText = $profileBlock + "`r`n"
    }
    else {
        $profileNewText = $profileBody + "`r`n`r`n" + $profileBlock + "`r`n"
    }
    $profileChanged = ($profileNewText -cne $profileOldText)

    Write-Host 'Plan:'
    Write-Host "  Install to: $InstallDir"
    if ($pathChanged) {
        Write-Host "  PATH: append '$InstallDir' to the user PATH at $PathKey"
    }
    else {
        Write-Host '  PATH: already contains the install directory (no change)'
    }
    if ($profileChanged) {
        Write-Host "  Profile: add/update the aw-swe function block in $ProfilePath"
    }
    else {
        Write-Host '  Profile: aw-swe block already up to date (no change)'
    }

    # --- Commit: payload -----------------------------------------------------
    if ($PSCmdlet.ShouldProcess($InstallDir, "Install aw-swe $Version")) {
        $commitStarted = $true

        if ($installDirExisted) {
            $installBackupDir = Join-Path $stagingRoot 'install-backup'
            Copy-Item -LiteralPath $InstallDir -Destination $installBackupDir -Recurse -Force -ErrorAction Stop
        }

        if (-not $installDirExisted) {
            New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
        }

        $installCopied = $true
        foreach ($item in @(Get-ChildItem -LiteralPath $extractDir -Force)) {
            Copy-Item -LiteralPath $item.FullName -Destination $InstallDir -Recurse -Force -ErrorAction Stop
        }
    }

    # --- Commit: user PATH (only after the payload is in place) --------------
    if ($pathChanged) {
        if ($PSCmdlet.ShouldProcess($PathKey, "Add '$InstallDir' to the user PATH")) {
            $commitStarted = $true
            $pathWritten = $true
            Set-AwSwePathValue -KeyPath $PathKey -Value $newPathValue -Kind $pathInfo.Kind
            Send-AwSweEnvironmentBroadcast
        }
    }

    # --- Commit: profile block ------------------------------------------------
    if ($profileChanged) {
        if ($PSCmdlet.ShouldProcess($ProfilePath, 'Add/update the aw-swe profile function')) {
            $commitStarted = $true

            $profileParent = Split-Path -Parent $ProfilePath
            if (-not [string]::IsNullOrWhiteSpace($profileParent) -and
                -not (Test-Path -LiteralPath $profileParent)) {
                New-Item -ItemType Directory -Path $profileParent -Force | Out-Null
            }

            $profileWritten = $true
            if ($profileExisted -and -not (Test-Path -LiteralPath $profileBackupPath)) {
                Copy-Item -LiteralPath $ProfilePath -Destination $profileBackupPath -Force -ErrorAction Stop
                $profileBackupCreated = $true
                Write-Host "  Profile backup created: $profileBackupPath"
            }

            Set-Content -LiteralPath $ProfilePath -Value $profileNewText -Encoding UTF8 -NoNewline -ErrorAction Stop
        }
    }

    # --- Commit: current session (never under -WhatIf) ------------------------
    if (-not $WhatIfPreference) {
        $sessionHasInstallDir = $false
        if (-not [string]::IsNullOrEmpty($env:Path)) {
            foreach ($sessionEntry in $env:Path.Split(';')) {
                if ((Get-AwSweNormalizedPath $sessionEntry) -eq $installNormalized) {
                    $sessionHasInstallDir = $true
                    break
                }
            }
        }

        if (-not $sessionHasInstallDir) {
            if ([string]::IsNullOrEmpty($env:Path)) {
                $env:Path = $InstallDir
            }
            else {
                $env:Path = $env:Path.TrimEnd(';') + ';' + $InstallDir
            }
        }

        $sessionFunction = [scriptblock]::Create("function aw-swe { & '$exeEscaped' @args }")
        Set-Item -Path 'Function:\aw-swe' -Value $sessionFunction -ErrorAction Stop
    }

    # --- Success report --------------------------------------------------------
    Write-Host ''
    Write-Host "$(if ($WhatIfPreference) { 'Would install' } else { 'Installed' }) aw-swe $Version"
    Write-Host "  Binary: $exePath"
    Write-Host "  Install directory: $InstallDir"
    if ($pathChanged) {
        if ($WhatIfPreference) {
            Write-Host "  PATH: would add '$InstallDir' to the user PATH at $PathKey (not written; -WhatIf)"
        }
        else {
            Write-Host "  PATH: added '$InstallDir' to the user PATH at $PathKey"
        }
    }
    else {
        Write-Host '  PATH: install directory was already present (no change)'
    }
    if ($profileChanged) {
        if ($WhatIfPreference) {
            Write-Host "  Profile: would add/update the aw-swe function block in $ProfilePath (not written; -WhatIf)"
        }
        else {
            Write-Host "  Profile: aw-swe function block written to $ProfilePath"
            if ($profileBackupCreated) {
                Write-Host "  Profile backup: $profileBackupPath"
            }
        }
    }
    else {
        Write-Host '  Profile: aw-swe block already up to date (no change)'
    }

    if ($WhatIfPreference) {
        Write-Host 'WhatIf: no changes were made to the install directory, PATH, or profile.'
    }
    else {
        Write-Host 'To use aw-swe in a terminal that is already open, run: . $PROFILE'
        Write-Host 'New terminals pick up the user PATH and profile automatically.'
    }
    Write-Host 'Verify with: aw-swe --help'
    Write-Host "Uninstall: delete $InstallDir, remove it from the user PATH, and delete the '# >>> aw-swe >>>' ... '# <<< aw-swe <<<' block from $ProfilePath."
}
catch {
    $installError = $_.Exception.Message

    if ($commitStarted) {
        Write-Host "Installation failed after changes began ($installError); rolling back..."
        $rollbackNotes = @()

        if ($profileWritten) {
            try {
                if ($profileExisted) {
                    Set-Content -LiteralPath $ProfilePath -Value $profileOldText -Encoding UTF8 -NoNewline -ErrorAction Stop
                    $rollbackNotes += 'profile restored to its pre-install content'
                }
                elseif (Test-Path -LiteralPath $ProfilePath) {
                    Remove-Item -LiteralPath $ProfilePath -Force -ErrorAction Stop
                    $rollbackNotes += 'created profile removed'
                }

                if ($profileBackupCreated -and (Test-Path -LiteralPath $profileBackupPath)) {
                    Remove-Item -LiteralPath $profileBackupPath -Force -ErrorAction Stop
                    $rollbackNotes += 'profile backup created by this run removed'
                }
            }
            catch {
                Write-Warning "Rollback of the profile failed: $($_.Exception.Message)"
            }
        }

        if ($pathWritten) {
            try {
                if ($null -ne $pathInfo -and $pathInfo.Exists) {
                    Set-AwSwePathValue -KeyPath $PathKey -Value ([string]$pathInfo.Value) -Kind $pathInfo.Kind
                    $rollbackNotes += 'user PATH restored to its pre-install value'
                }
                elseif ($null -ne $pathInfo -and $pathInfo.KeyExists) {
                    Remove-AwSwePathValue -KeyPath $PathKey
                    $rollbackNotes += 'added PATH value removed (the key itself was left in place)'
                }
                elseif (Test-Path -LiteralPath $PathKey) {
                    Remove-Item -LiteralPath $PathKey -Recurse -Force -ErrorAction Stop
                    $rollbackNotes += 'PATH key created by this run removed'
                }
                Send-AwSweEnvironmentBroadcast
            }
            catch {
                Write-Warning "Rollback of the user PATH failed: $($_.Exception.Message)"
            }
        }

        if ($installCopied) {
            try {
                if ($installDirExisted -and -not [string]::IsNullOrWhiteSpace($installBackupDir) -and
                    (Test-Path -LiteralPath $installBackupDir)) {
                    if (Test-Path -LiteralPath $InstallDir) {
                        Remove-Item -LiteralPath $InstallDir -Recurse -Force -ErrorAction Stop
                    }
                    Copy-Item -LiteralPath $installBackupDir -Destination $InstallDir -Recurse -Force -ErrorAction Stop
                    $rollbackNotes += 'install directory restored to its pre-install content'
                }
                elseif (Test-Path -LiteralPath $InstallDir) {
                    Remove-Item -LiteralPath $InstallDir -Recurse -Force -ErrorAction Stop
                    $rollbackNotes += 'partially installed directory removed'
                }
            }
            catch {
                Write-Warning "Rollback of the install directory failed: $($_.Exception.Message)"
            }
        }

        $env:Path = $sessionPathOriginal

        if ($rollbackNotes.Count -gt 0) {
            Write-Host ("Rollback: " + ($rollbackNotes -join '; ') + '.')
        }
        else {
            Write-Host 'Rollback: no completed changes needed to be undone.'
        }
    }

    throw $installError
}
finally {
    if (-not [string]::IsNullOrWhiteSpace($stagingRoot) -and (Test-Path -LiteralPath $stagingRoot)) {
        try {
            $savedWhatIf = $WhatIfPreference; $WhatIfPreference = $false
            Remove-Item -LiteralPath $stagingRoot -Recurse -Force -ErrorAction Stop
            $WhatIfPreference = $savedWhatIf
        }
        catch {
            Write-Warning "Could not remove staging directory '$stagingRoot': $($_.Exception.Message)"
        }
    }
}
