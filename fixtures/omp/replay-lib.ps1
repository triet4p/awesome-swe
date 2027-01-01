# Shared helpers for the OMP acceptance launcher.
# Every path is relative to the launcher location, a caller-supplied scratch
# root, or an explicit caller argument; no build tree, PATH lookup for aw-swe,
# or candidate configuration is assumed.

$script:ReportSchema = 'aw-swe-omp-acceptance-report/1'
$script:ForbiddenJsonKeys = @(
    'stdout', 'stderr', 'raw_output', 'raw_log', 'transcript', 'prompt_text', 'argv'
)

function Get-Sha256Hex {
    param([Parameter(Mandatory = $true)][string]$Path)
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Get-TextSha256 {
    param([Parameter(Mandatory = $true)][string]$Text)
    $bytes = [System.Text.UTF8Encoding]::new($false).GetBytes($Text)
    return ([System.Security.Cryptography.SHA256]::HashData($bytes) | ForEach-Object { $_.ToString('x2') }) -join ''
}

function Write-Utf8NoBom {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][string]$Text
    )
    $parent = Split-Path -Parent $Path
    if ($parent -and -not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    [System.IO.File]::WriteAllText($Path, $Text, [System.Text.UTF8Encoding]::new($false))
}

function Test-PathUnder {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][string]$Root
    )
    $full = [System.IO.Path]::GetFullPath($Path).TrimEnd('\', '/')
    $base = [System.IO.Path]::GetFullPath($Root).TrimEnd('\', '/')
    return $full.Equals($base, [System.StringComparison]::OrdinalIgnoreCase) -or
        $full.StartsWith($base + [System.IO.Path]::DirectorySeparatorChar, [System.StringComparison]::OrdinalIgnoreCase)
}

function Find-Executable {
    param([Parameter(Mandatory = $true)][string[]]$Names)
    foreach ($name in $Names) {
        $command = Get-Command $name -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($null -ne $command) { return [string]$command.Source }
    }
    return $null
}

function Invoke-Process {
    param(
        [Parameter(Mandatory = $true)][string]$FilePath,
        [string[]]$Arguments = @(),
        [string]$WorkingDirectory = '',
        [hashtable]$Environment = @{},
        [int]$TimeoutMs = 120000,
        [string]$StandardInputText = $null
    )
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $FilePath
    $psi.UseShellExecute = $false
    $psi.RedirectStandardInput = $true
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.StandardOutputEncoding = [System.Text.UTF8Encoding]::new($false)
    $psi.StandardErrorEncoding = [System.Text.UTF8Encoding]::new($false)
    if ($WorkingDirectory) { $psi.WorkingDirectory = $WorkingDirectory }
    foreach ($argument in $Arguments) { $psi.ArgumentList.Add([string]$argument) }
    foreach ($key in @($psi.Environment.Keys)) {
        if ($key -like 'GIT_*' -or $key -like 'AW_SWE_*') { [void]$psi.Environment.Remove($key) }
    }
    foreach ($entry in $Environment.GetEnumerator()) {
        $psi.Environment[[string]$entry.Key] = [string]$entry.Value
    }
    $started = [DateTime]::UtcNow
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $psi
    [void]$process.Start()
    $outTask = $process.StandardOutput.ReadToEndAsync()
    $errTask = $process.StandardError.ReadToEndAsync()
    try {
        if ($null -ne $StandardInputText) { $process.StandardInput.Write($StandardInputText) }
        $process.StandardInput.Close()
    } catch { }
    $timedOut = $false
    if (-not $process.WaitForExit($TimeoutMs)) {
        $timedOut = $true
        try { $process.Kill($true) } catch { }
        [void]$process.WaitForExit(5000)
    }
    $stdout = ''
    $stderr = ''
    try { if ($outTask.Wait(5000)) { $stdout = $outTask.Result } } catch { }
    try { if ($errTask.Wait(5000)) { $stderr = $errTask.Result } } catch { }
    $elapsed = [int]([DateTime]::UtcNow - $started).TotalMilliseconds
    $exitCode = if ($timedOut) { -1 } else { $process.ExitCode }
    $process.Dispose()
    return [pscustomobject]@{
        ExitCode = $exitCode
        StdOut = $stdout
        StdErr = $stderr
        TimedOut = $timedOut
        ElapsedMs = $elapsed
    }
}

function Remove-Ansi {
    param([string]$Text)
    if (-not $Text) { return '' }
    return [regex]::Replace($Text, '\x1b\[[0-9;?]*[A-Za-z]', '')
}

function Invoke-GitFixtureCommand {
    param(
        [Parameter(Mandatory = $true)][string]$Root,
        [Parameter(Mandatory = $true)][string[]]$Arguments,
        [hashtable]$Environment = @{}
    )
    $result = Invoke-Process -FilePath 'git' -Arguments (@('-C', $Root) + $Arguments) `
        -WorkingDirectory $Root -Environment $Environment -TimeoutMs 60000
    if ($result.TimedOut -or $result.ExitCode -ne 0) {
        throw ('git ' + ($Arguments -join ' ') + ' failed')
    }
    return $result.StdOut.Trim()
}

function New-GitFixture {
    param(
        [Parameter(Mandatory = $true)][string]$Root,
        [string]$SourceRoot = '',
        [string]$Binary = '',
        [string]$CatalogSubset = ''
    )
    if (Test-Path -LiteralPath $Root) { Remove-Item -LiteralPath $Root -Recurse -Force }
    New-Item -ItemType Directory -Path $Root -Force | Out-Null
    $commitEnv = @{
        GIT_AUTHOR_NAME = 'OMP Fixture'
        GIT_AUTHOR_EMAIL = 'omp-fixture@example.invalid'
        GIT_COMMITTER_NAME = 'OMP Fixture'
        GIT_COMMITTER_EMAIL = 'omp-fixture@example.invalid'
        GIT_AUTHOR_DATE = '2020-01-01T00:00:00Z'
        GIT_COMMITTER_DATE = '2020-01-01T00:00:00Z'
        GIT_CONFIG_NOSYSTEM = '1'
    }
    [void](Invoke-GitFixtureCommand -Root $Root -Arguments @('init', '--quiet', '-b', 'main') -Environment $commitEnv)
    foreach ($config in @(
            @('config', 'core.autocrlf', 'false'),
            @('config', 'user.name', 'OMP Fixture'),
            @('config', 'user.email', 'omp-fixture@example.invalid'),
            @('config', 'commit.gpgsign', 'false')
        )) {
        [void](Invoke-GitFixtureCommand -Root $Root -Arguments $config -Environment $commitEnv)
    }
    if ($CatalogSubset) {
        if (-not $SourceRoot -or -not $Binary) { throw 'fixture catalog requires source root and binary' }
        foreach ($relative in @('.swe/policy.toml', 'tools/python-floor.lock', 'tools/ruff.lock')) {
            $source = Join-Path $SourceRoot ($relative.Replace('/', '\'))
            if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { throw "catalog input missing: $relative" }
            $destination = Join-Path $Root ($relative.Replace('/', '\'))
            New-Item -ItemType Directory -Path (Split-Path -Parent $destination) -Force | Out-Null
            Copy-Item -LiteralPath $source -Destination $destination -Force
        }
        $init = Invoke-Process -FilePath $Binary -Arguments @(
            'catalog', 'init', '--root', $Root, '--only', $CatalogSubset, '--json'
        ) -WorkingDirectory $Root -TimeoutMs 60000
        if ($init.TimedOut -or $init.ExitCode -ne 0) { throw 'fixture catalog init failed' }
    }
    New-Item -ItemType Directory -Path (Join-Path $Root 'src') -Force | Out-Null
    Write-Utf8NoBom -Path (Join-Path $Root 'src\app.py') -Text "x = 1`n"
    Write-Utf8NoBom -Path (Join-Path $Root 'README.md') -Text "# base`n"
    [void](Invoke-GitFixtureCommand -Root $Root -Arguments @('add', '--all') -Environment $commitEnv)
    [void](Invoke-GitFixtureCommand -Root $Root -Arguments @('commit', '--quiet', '-m', 'base') -Environment $commitEnv)
    $baseOid = Invoke-GitFixtureCommand -Root $Root -Arguments @('rev-parse', 'HEAD') -Environment $commitEnv
    Write-Utf8NoBom -Path (Join-Path $Root 'src\app.py') -Text "# fixture head`nimport os`n"
    [void](Invoke-GitFixtureCommand -Root $Root -Arguments @('add', '--all') -Environment $commitEnv)
    [void](Invoke-GitFixtureCommand -Root $Root -Arguments @('commit', '--quiet', '-m', 'head') -Environment $commitEnv)
    $headOid = Invoke-GitFixtureCommand -Root $Root -Arguments @('rev-parse', 'HEAD') -Environment $commitEnv
    $previousOid = Invoke-GitFixtureCommand -Root $Root -Arguments @('rev-parse', 'HEAD~1') -Environment $commitEnv
    $oidPattern = '^(?:[0-9a-f]{40}|[0-9a-f]{64})$'
    if ($baseOid -notmatch $oidPattern -or $headOid -notmatch $oidPattern -or $previousOid -ne $baseOid) {
        throw 'fixture did not resolve deterministic base/head OIDs'
    }
    return [pscustomobject]@{ Root = $Root; BaseOid = $baseOid; HeadOid = $headOid }
}

function Get-TreeDigest {
    param([Parameter(Mandatory = $true)][string]$Root)
    $rootFull = [System.IO.Path]::GetFullPath($Root).TrimEnd('\', '/')
    if (-not (Test-Path -LiteralPath $rootFull)) { return 'missing' }
    $lines = New-Object 'System.Collections.Generic.List[string]'
    $stack = [System.Collections.Generic.Stack[string]]::new()
    $stack.Push($rootFull)
    while ($stack.Count -gt 0) {
        $dir = $stack.Pop()
        foreach ($entry in [System.IO.Directory]::EnumerateFileSystemEntries($dir)) {
            $attributes = [System.IO.File]::GetAttributes($entry)
            if (($attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
                $relative = $entry.Substring($rootFull.Length).TrimStart('\', '/').Replace('\', '/')
                $lines.Add("$relative=<reparse>")
                continue
            }
            if (($attributes -band [System.IO.FileAttributes]::Directory) -ne 0) {
                $stack.Push($entry)
                continue
            }
            $relative = $entry.Substring($rootFull.Length).TrimStart('\', '/').Replace('\', '/')
            $lines.Add("$relative=$(Get-Sha256Hex -Path $entry)")
        }
    }
    $sorted = $lines.ToArray()
    [Array]::Sort($sorted, [System.StringComparer]::Ordinal)
    return Get-TextSha256 -Text (($sorted -join "`n") + "`n")
}

function New-ReplayWorkspace {
    param(
        [Parameter(Mandatory = $true)][string]$SourceRoot,
        [Parameter(Mandatory = $true)][string]$MirrorRoot
    )
    if (Test-Path -LiteralPath $MirrorRoot) { Remove-Item -LiteralPath $MirrorRoot -Recurse -Force }
    $integrations = Join-Path $MirrorRoot 'integrations'
    New-Item -ItemType Directory -Path $integrations -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $SourceRoot 'integrations\omp') -Destination $integrations -Recurse -Force
    foreach ($relative in @('.swe/policy.toml', 'tools/python-floor.lock', 'tools/ruff.lock', 'install.ps1')) {
        $source = Join-Path $SourceRoot ($relative.Replace('/', '\'))
        if (-not (Test-Path -LiteralPath $source -PathType Leaf)) { continue }
        $destination = Join-Path $MirrorRoot ($relative.Replace('/', '\'))
        New-Item -ItemType Directory -Path (Split-Path -Parent $destination) -Force | Out-Null
        Copy-Item -LiteralPath $source -Destination $destination -Force
    }
    New-Item -ItemType Directory -Path (Join-Path $MirrorRoot '.tmp') -Force | Out-Null
    return [pscustomobject]@{
        Root = $MirrorRoot
        SourceDigest = Get-TreeDigest -Root $MirrorRoot
    }
}

function New-CaseRow {
    param(
        [Parameter(Mandatory = $true)][string]$Id,
        [Parameter(Mandatory = $true)][string]$Criterion,
        [Parameter(Mandatory = $true)][string]$Title,
        [string]$Channel = 'replay',
        [Parameter(Mandatory = $true)][string]$Verdict,
        [string]$Reason = '',
        [hashtable]$Metrics = @{},
        [string]$Oracle = '',
        [string]$Detail = ''
    )
    $row = [ordered]@{
        id = $Id
        criterion = $Criterion
        title = $Title
        channel = $Channel
        verdict = $Verdict
    }
    if ($Reason) { $row.reason = $Reason }
    if ($Detail) { $row.detail = $Detail }
    if ($Oracle) { $row.oracle = $Oracle }
    if ($Metrics -and $Metrics.Count -gt 0) { $row.metrics = $Metrics }
    return $row
}

function New-AcceptanceReport {
    param(
        [Parameter(Mandatory = $true)][string]$Mode,
        [Parameter(Mandatory = $true)][string]$Layer,
        [string]$BinaryVersion = '',
        [string]$BinarySha256 = '',
        [hashtable]$Toolchain = @{},
        [object[]]$Preconditions = @(),
        [object]$Fixture = $null,
        [object]$Profile = $null,
        [object[]]$Cases = @(),
        [int]$PlannedCases = 0,
        [string[]]$Notes = @(),
        [string]$ForcedSetupReason = ''
    )
    $casesArray = @($Cases)
    $counts = [ordered]@{
        cases = $casesArray.Count
        pass = @($casesArray | Where-Object { $_.verdict -eq 'pass' }).Count
        fail = @($casesArray | Where-Object { $_.verdict -eq 'fail' }).Count
        setup_error = @($casesArray | Where-Object { $_.verdict -eq 'setup_error' }).Count
        unmeasured = @($casesArray | Where-Object { $_.verdict -eq 'unmeasured' }).Count
    }
    $caseCountMismatch = ($PlannedCases -le 0) -or ($casesArray.Count -ne $PlannedCases)
    $verdict = 'pass'
    $exitCode = 0
    if ($ForcedSetupReason -or $counts.setup_error -gt 0 -or $caseCountMismatch) {
        $verdict = 'setup_error'; $exitCode = 2
    } elseif ($counts.fail -gt 0) {
        $verdict = 'fail'; $exitCode = 1
    } elseif ($counts.unmeasured -gt 0) {
        $verdict = 'unmeasured'; $exitCode = 3
    }
    $report = [ordered]@{
        schema = $script:ReportSchema
        mode = $Mode
        layer = $Layer
        verdict = $verdict
        exit_code = $exitCode
        planned_cases = $PlannedCases
        binary = [ordered]@{ version = $BinaryVersion; sha256 = $BinarySha256 }
        toolchain = $Toolchain
        preconditions = @($Preconditions)
        fixture = $Fixture
        profile = $Profile
        counts = $counts
        cases = $casesArray
        notes = @($Notes)
    }
    if ($ForcedSetupReason) {
        $report['reason'] = $ForcedSetupReason
    } elseif ($caseCountMismatch) {
        $report['reason'] = 'planned_case_count_mismatch'
    }
    return $report
}

function Find-ForbiddenJsonKey {
    param($Value, [string]$Key)
    if ($null -eq $Value) { return $false }
    if ($Value -is [System.Collections.IDictionary]) {
        foreach ($entry in $Value.GetEnumerator()) {
            if ([string]$entry.Key -ieq $Key) { return $true }
            if (Find-ForbiddenJsonKey -Value $entry.Value -Key $Key) { return $true }
        }
        return $false
    }
    if ($Value -is [System.Collections.IEnumerable] -and $Value -isnot [string]) {
        foreach ($item in $Value) {
            if (Find-ForbiddenJsonKey -Value $item -Key $Key) { return $true }
        }
        return $false
    }
    if ($Value -is [pscustomobject]) {
        foreach ($property in $Value.PSObject.Properties) {
            if ($property.Name -ieq $Key) { return $true }
            if (Find-ForbiddenJsonKey -Value $property.Value -Key $Key) { return $true }
        }
    }
    return $false
}

function Find-ReportLeak {
    param(
        [Parameter(Mandatory = $true)][string]$Text,
        [Parameter(Mandatory = $true)]$Object,
        [string[]]$Roots = @()
    )
    if ($Text -match 'SYNTHETIC-CANARY') { return 'canary_token' }
    if ($Text -match '(?i)(?<![A-Za-z0-9])[A-Za-z]:[\\/]') { return 'absolute_path' }
    if ($Text -match '\\\\[A-Za-z0-9._-]+\\') { return 'unc_path' }
    foreach ($root in $Roots) {
        if ($root -and $Text.IndexOf($root, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
            return 'absolute_path'
        }
    }
    foreach ($key in $script:ForbiddenJsonKeys) {
        if (Find-ForbiddenJsonKey -Value $Object -Key $key) { return 'raw_output_key' }
    }
    return $null
}

function Write-AcceptanceReport {
    param(
        [Parameter(Mandatory = $true)]$Report,
        [Parameter(Mandatory = $true)][string]$Path,
        [string[]]$Roots = @()
    )
    $json = $Report | ConvertTo-Json -Depth 16
    $leak = Find-ReportLeak -Text $json -Object $Report -Roots $Roots
    if ($leak) {
        $fallback = [ordered]@{
            schema = $script:ReportSchema
            mode = [string]$Report.mode
            layer = [string]$Report.layer
            verdict = 'setup_error'
            exit_code = 2
            reason = 'redaction_scan_failed'
            planned_cases = [int]$Report.planned_cases
            binary = $Report.binary
            counts = [ordered]@{ cases = 0; pass = 0; fail = 0; setup_error = 0; unmeasured = 0 }
            cases = @()
            notes = @()
            canary_scan = [ordered]@{ status = 'fail'; leak_kind = $leak; patterns = @('canary_token', 'absolute_path', 'unc_path', 'raw_output_key') }
        }
        $json = $fallback | ConvertTo-Json -Depth 10
        Write-Utf8NoBom -Path $Path -Text ($json + "`n")
        return [pscustomobject]@{ Ok = $false; Sha256 = Get-Sha256Hex -Path $Path; LeakKind = $leak; Report = $fallback }
    }
    $Report['canary_scan'] = [ordered]@{
        status = 'pass'
        patterns = @('canary_token', 'absolute_path', 'unc_path', 'raw_output_key')
    }
    $json = $Report | ConvertTo-Json -Depth 16
    Write-Utf8NoBom -Path $Path -Text ($json + "`n")
    return [pscustomobject]@{ Ok = $true; Sha256 = Get-Sha256Hex -Path $Path; LeakKind = ''; Report = $Report }
}

function Write-ReportSummary {
    param(
        [Parameter(Mandatory = $true)]$Report,
        [Parameter(Mandatory = $true)][string]$ReportPath
    )
    Write-Output ("MODE={0} LAYER={1}" -f $Report.mode, $Report.layer)
    foreach ($case in @($Report.cases)) {
        $reason = '-'
        if ($case.Contains('reason') -and $case['reason']) { $reason = [string]$case['reason'] }
        Write-Output ("CASE={0} VERDICT={1} REASON={2}" -f $case.id, $case.verdict, $reason)
    }
    $counts = $Report.counts
    Write-Output ("CASES={0} PASS={1} FAIL={2} UNMEASURED={3} SETUP_ERROR={4}" -f `
            $counts.cases, $counts.pass, $counts.fail, $counts.unmeasured, $counts.setup_error)
    if ($Report.Contains('reason') -and $Report['reason']) {
        Write-Output ("REASON={0}" -f $Report['reason'])
    }
    Write-Output ("VERDICT={0}" -f $Report.verdict)
    $cwd = (Get-Location).Path
    $relative = [System.IO.Path]::GetRelativePath($cwd, $ReportPath).Replace('\', '/')
    if ($relative.StartsWith('..')) {
        $relative = (Split-Path -Leaf $ReportPath) + ' (under -Scratch)'
    }
    Write-Output ("REPORT={0}" -f $relative)
}

function ConvertTo-FilteredDetail {
    param([string]$Text, [string[]]$Roots = @())
    if (-not $Text) { return '' }
    $value = $Text
    foreach ($root in $Roots) {
        if ($root) { $value = $value.Replace($root, '<path>') }
    }
    $value = [regex]::Replace($value, '(?i)(?<![A-Za-z0-9])[A-Za-z]:[\\/][^\s"'']*', '<path>')
    $value = [regex]::Replace($value, '\\\\[^\s"'']+', '<path>')
    $value = ($value -replace '[\r\n\t]+', ' ').Trim()
    if ($value.Length -gt 180) { $value = $value.Substring(0, 180) }
    return $value
}
