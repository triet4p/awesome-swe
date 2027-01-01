# Shared helpers for the cold planner replay launcher.
# All paths are relative to the launcher location or the caller-supplied
# scratch; no build tree, PATH lookup, or candidate configuration is used.

$script:CANARY_TOKEN = 'SYNTHETIC-CANARY-DO-NOT-EMIT'
$script:CANARY_BINARIES = @('ruff.bat', 'pyright.bat', 'pytest.bat', 'aw-swe-runner.bat', 'aw-swe-gate.bat', 'python.bat')

function ConvertTo-CanonicalPath {
    param([Parameter(Mandatory = $true)][string]$Path)
    $full = [System.IO.Path]::GetFullPath($Path)
    if ($IsWindows -and -not $full.StartsWith('\\?\', [System.StringComparison]::Ordinal)) {
        return '\\?\' + $full
    }
    return $full
}

function Get-Sha256Hex {
    param([Parameter(Mandatory = $true)][string]$Path)
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Write-Utf8NoBom {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][string]$Text
    )
    $parent = Split-Path -Parent $Path
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    [System.IO.File]::WriteAllText($Path, $Text, [System.Text.UTF8Encoding]::new($false))
}

function Write-Bytes {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [byte[]]$Bytes
    )
    $parent = Split-Path -Parent $Path
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    [System.IO.File]::WriteAllBytes($Path, $Bytes)
}

function Invoke-Captured {
    param(
        [Parameter(Mandatory = $true)][string]$Executable,
        [string[]]$Arguments = @(),
        [string]$WorkingDirectory,
        [hashtable]$Environment = @{},
        [string]$StdinText = ''
    )
    $psi = [System.Diagnostics.ProcessStartInfo]::new()
    $psi.FileName = $Executable
    foreach ($arg in $Arguments) { $psi.ArgumentList.Add($arg) | Out-Null }
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.RedirectStandardInput = ($StdinText.Length -gt 0)
    $psi.UseShellExecute = $false
    if ($WorkingDirectory) { $psi.WorkingDirectory = $WorkingDirectory }
    foreach ($name in $Environment.Keys) {
        $value = $Environment[$name]
        if ($null -eq $value) { $psi.Environment.Remove($name) | Out-Null }
        else { $psi.Environment[$name] = [string]$value }
    }
    $proc = [System.Diagnostics.Process]::Start($psi)
    if ($StdinText.Length -gt 0) {
        $proc.StandardInput.Write($StdinText)
        $proc.StandardInput.Close()
    }
    $stdoutTask = $proc.StandardOutput.ReadToEndAsync()
    $stderrTask = $proc.StandardError.ReadToEndAsync()
    $proc.WaitForExit()
    $stdout = $stdoutTask.GetAwaiter().GetResult()
    $stderr = $stderrTask.GetAwaiter().GetResult()
    return [pscustomobject]@{
        exit = $proc.ExitCode
        stdout = $stdout
        stderr = $stderr
    }
}

function Invoke-GitFixture {
    param(
        [Parameter(Mandatory = $true)][string]$Repo,
        [Parameter(Mandatory = $true)][string[]]$Arguments,
        [switch]$Text
    )
    $envMap = @{
        GIT_CONFIG_NOSYSTEM = '1'
        GIT_NO_REPLACE_OBJECTS = '1'
        GIT_TERMINAL_PROMPT = '0'
        GIT_DIR = $null
        GIT_WORK_TREE = $null
        GIT_INDEX_FILE = $null
        GIT_OBJECT_DIRECTORY = $null
        GIT_COMMON_DIR = $null
        GIT_CONFIG = $null
        GIT_AUTHOR_NAME = 'Replay Fixture'
        GIT_AUTHOR_EMAIL = 'replay-fixture@example.invalid'
        GIT_COMMITTER_NAME = 'Replay Fixture'
        GIT_COMMITTER_EMAIL = 'replay-fixture@example.invalid'
        GIT_AUTHOR_DATE = '2001-01-01T00:00:00Z'
        GIT_COMMITTER_DATE = '2001-01-01T00:00:00Z'
    }
    $call = Invoke-Captured -Executable 'git' -Arguments (@('-C', $Repo) + $Arguments) -Environment $envMap
    if ($call.exit -ne 0) {
        throw "fixture git $($Arguments -join ' ') failed: $($call.stderr.Trim())"
    }
    if ($Text) { return $call.stdout.Trim() }
    return $call
}

function Escape-TomlString {
    param([Parameter(Mandatory = $true)][string]$Value)
    return $Value.Replace('\', '\\').Replace('"', '\"')
}

function Get-PlainPath {
    param([Parameter(Mandatory = $true)][string]$Path)
    if ($Path.StartsWith('\\?\', [System.StringComparison]::Ordinal)) {
        return $Path.Substring(4)
    }
    return $Path
}

function New-FanoutEnv {
    param(
        [Parameter(Mandatory = $true)][string]$CanaryBin,
        [hashtable]$Extra = @{}
    )
    $envMap = @{
        PATH = $CanaryBin + [System.IO.Path]::PathSeparator + [System.Environment]::GetEnvironmentVariable('PATH')
        GIT_CONFIG_NOSYSTEM = '1'
        GIT_NO_REPLACE_OBJECTS = '1'
        GIT_TERMINAL_PROMPT = '0'
        GIT_DIR = $null
        GIT_WORK_TREE = $null
        GIT_INDEX_FILE = $null
        GIT_OBJECT_DIRECTORY = $null
        GIT_COMMON_DIR = $null
        GIT_CONFIG = $null
        PYRIGHT_PYTHON_CACHE_DIR = $null
        PYRIGHT_PYTHON_FORCE_VERSION = $null
        PYRIGHT_PYTHON_IGNORE_WARNINGS = '1'
    }
    foreach ($name in $Extra.Keys) { $envMap[$name] = $Extra[$name] }
    return $envMap
}

function Copy-FixtureTree {
    param(
        [Parameter(Mandatory = $true)][string]$Source,
        [Parameter(Mandatory = $true)][string]$Destination
    )
    if (Test-Path -LiteralPath $Destination) { Remove-Item -LiteralPath $Destination -Recurse -Force }
    New-Item -ItemType Directory -Path $Destination -Force | Out-Null
    Get-ChildItem -LiteralPath $Source -Recurse -Force | ForEach-Object {
        $relative = $_.FullName.Substring($Source.Length).TrimStart('\', '/')
        $target = Join-Path $Destination $relative
        if ($_.PSIsContainer) {
            New-Item -ItemType Directory -Path $target -Force | Out-Null
        } else {
            $parent = Split-Path -Parent $target
            if (-not (Test-Path -LiteralPath $parent)) { New-Item -ItemType Directory -Path $parent -Force | Out-Null }
            Copy-Item -LiteralPath $_.FullName -Destination $target -Force
        }
    }
}

function New-CaseRepository {
    param(
        [Parameter(Mandatory = $true)][object]$Case,
        [Parameter(Mandatory = $true)][object]$Matrix,
        [Parameter(Mandatory = $true)][string]$BaseDir,
        [Parameter(Mandatory = $true)][string]$Repo,
        [Parameter(Mandatory = $true)][string]$Bin,
        [Parameter(Mandatory = $true)][string]$ToolsDir,
        [hashtable]$ToolPaths = @{}
    )
    Copy-FixtureTree -Source $BaseDir -Destination $Repo
    $hooks = Join-Path (Split-Path -Parent $Repo) 'empty-hooks'
    New-Item -ItemType Directory -Path $hooks -Force | Out-Null
    Invoke-GitFixture -Repo $Repo -Arguments @('init', '--quiet') | Out-Null
    $branch = Invoke-GitFixture -Repo $Repo -Arguments @('symbolic-ref', '--short', 'HEAD') -Text
    Invoke-GitFixture -Repo $Repo -Arguments @('config', 'core.autocrlf', 'false') | Out-Null
    Invoke-GitFixture -Repo $Repo -Arguments @('config', 'core.hooksPath', $hooks) | Out-Null
    Invoke-GitFixture -Repo $Repo -Arguments @('config', 'commit.gpgsign', 'false') | Out-Null

    $catalog = Invoke-Captured -Executable $Bin -Arguments @(
        'catalog', 'init', '--root', $Repo, '--only', $Matrix.catalog_subset, '--json'
    ) -Environment (New-FanoutEnv -CanaryBin (Join-Path (Split-Path -Parent $ToolsDir) 'canary-bin'))
    if ($catalog.exit -ne 0) {
        throw "catalog init failed for $($Case.id): $($catalog.stderr.Trim())"
    }

    if ($Case.gate -eq 'permitted') {
        $gateScript = (ConvertTo-CanonicalPath (Join-Path $ToolsDir 'gate-probe.ps1'))
        $gateEsc = Escape-TomlString -Value $gateScript
        $gateText = "schema = 1`n`n[[gates]]`nid = `"caller-gate`"`nargv = [`"$gateEsc`", `"--version`"]`n"
        Write-Utf8NoBom -Path (Join-Path $Repo 'gates.toml') -Text $gateText
        $contractDir = Join-Path (Split-Path -Parent $ToolsDir) 'contracts'
        $contractPath = Join-Path $contractDir "$($Case.id).toml"
        Write-Utf8NoBom -Path $contractPath -Text $gateText
    }

    Invoke-GitFixture -Repo $Repo -Arguments @('add', '--all') | Out-Null
    Invoke-GitFixture -Repo $Repo -Arguments @('commit', '--quiet', '-m', 'base') | Out-Null
    $baseOid = Invoke-GitFixture -Repo $Repo -Arguments @('rev-parse', 'HEAD') -Text
    $extraOids = @{}

    if ($Case.PSObject.Properties.Name -contains 'base_alt' -and $Case.base_alt -and $Case.base_alt.files) {
        Invoke-GitFixture -Repo $Repo -Arguments @('checkout', '--quiet', '-b', 'replay-base-alt', $baseOid) | Out-Null
        foreach ($name in $Case.base_alt.files.PSObject.Properties.Name) {
            Write-Utf8NoBom -Path (Join-Path $Repo $name) -Text ([string]$Case.base_alt.files.$name)
        }
        Invoke-GitFixture -Repo $Repo -Arguments @('add', '--all') | Out-Null
        Invoke-GitFixture -Repo $Repo -Arguments @('commit', '--quiet', '-m', 'base-alt') | Out-Null
        $extraOids['B2'] = Invoke-GitFixture -Repo $Repo -Arguments @('rev-parse', 'HEAD') -Text
        Invoke-GitFixture -Repo $Repo -Arguments @('checkout', '--quiet', $branch) | Out-Null
    }

    $head = $Case.head
    if ($head.files) {
        foreach ($name in $head.files.PSObject.Properties.Name) {
            $text = [string]$head.files.$name
            $text = $text.Replace('<powershell>', (Escape-TomlString -Value (Get-PlainPath $ToolPaths.powershell)))
            $text = $text.Replace('<sentinel-child>', (Escape-TomlString -Value (Get-PlainPath (Join-Path $ToolsDir 'sentinel-child.ps1'))))
            Write-Utf8NoBom -Path (Join-Path $Repo $name) -Text $text
        }
    }
    if ($head.binary) {
        foreach ($name in $head.binary.PSObject.Properties.Name) {
            Write-Bytes -Path (Join-Path $Repo $name) -Bytes ([byte[]]@($head.binary.$name))
        }
    }
    if ($head.rename) {
        foreach ($move in $head.rename) {
            $dest = Join-Path $Repo $move.to
            $parent = Split-Path -Parent $dest
            if (-not (Test-Path -LiteralPath $parent)) { New-Item -ItemType Directory -Path $parent -Force | Out-Null }
            Invoke-GitFixture -Repo $Repo -Arguments @('mv', $move.from, $move.to) | Out-Null
        }
    }
    if ($head.delete) {
        foreach ($name in $head.delete) {
            Remove-Item -LiteralPath (Join-Path $Repo $name) -Force
        }
    }
    Invoke-GitFixture -Repo $Repo -Arguments @('add', '--all') | Out-Null
    Invoke-GitFixture -Repo $Repo -Arguments @('commit', '--quiet', '-m', 'head') | Out-Null
    $headOid = Invoke-GitFixture -Repo $Repo -Arguments @('rev-parse', 'HEAD') -Text

    if ($Case.PSObject.Properties.Name -contains 'extra_commits' -and @($Case.extra_commits).Count -gt 0) {
        Invoke-GitFixture -Repo $Repo -Arguments @('checkout', '--quiet', '-b', 'replay-extra-commits') | Out-Null
        foreach ($extra in @($Case.extra_commits)) {
            foreach ($name in $extra.files.PSObject.Properties.Name) {
                Write-Utf8NoBom -Path (Join-Path $Repo $name) -Text ([string]$extra.files.$name)
            }
            Invoke-GitFixture -Repo $Repo -Arguments @('add', '--all') | Out-Null
            Invoke-GitFixture -Repo $Repo -Arguments @('commit', '--quiet', '-m', $extra.message) | Out-Null
            $extraOids[[string]$extra.id] = Invoke-GitFixture -Repo $Repo -Arguments @('rev-parse', 'HEAD') -Text
        }
        Invoke-GitFixture -Repo $Repo -Arguments @('checkout', '--quiet', $branch) | Out-Null
    }

    return [pscustomobject]@{
        base = $baseOid
        head = $headOid
        extra_oids = $extraOids
        diff = (Invoke-GitFixture -Repo $Repo -Arguments @('diff', '--name-status', $baseOid, $headOid) -Text)
    }
}

function New-CallerScopes {
    param(
        [Parameter(Mandatory = $true)][object]$Matrix,
        [Parameter(Mandatory = $true)][string]$ProfileName
    )
    $profile = $Matrix.scope_profiles.$ProfileName
    if ($null -eq $profile) { throw "unknown scope profile: $ProfileName" }
    $scopes = @()
    foreach ($entry in $Matrix.scope_catalog) {
        $over = $profile.overrides."$($entry.rule_id)"
        if (-not $over -and $entry.PSObject.Properties.Name -contains 'index') {
            $over = $profile.overrides."$($entry.index)"
        }
        $granularity = if ($over -and $over.granularity) { [string]$over.granularity } else { [string]$profile.granularity }
        $targetsRaw = if ($over -and $over.targets) { @($over.targets) } else { @($profile.targets) }
        $rootsRaw = if ($over -and $over.roots) { @($over.roots) } else { @($profile.roots) }
        $targets = [string[]]@($targetsRaw)
        $roots = [string[]]@($rootsRaw)
        $widening = if ($over -and $over.widening) { [string]$over.widening } else { [string]$profile.widening }
        if ($ProfileName -eq 'none') { continue }
        $scopeRow = [ordered]@{}
        if ($entry.PSObject.Properties.Name -contains 'index') { $scopeRow['obligation_index'] = [int]$entry.index }
        $scopeRow['rule_id'] = [string]$entry.rule_id
        $scopeRow['verifier'] = [string]$entry.verifier
        $scopeRow['tool_version'] = '0.11.13'
        $scopeRow['granularity'] = $granularity
        $scopeRow['language'] = [string]$entry.language
        $scopeRow['roots'] = $roots
        $scopeRow['narrowing_proof'] = [string]$profile.narrowing_proof
        $scopeRow['consumer_coverage_proof'] = [string]$profile.consumer_coverage_proof
        $scopeRow['widening'] = $widening
        $scopeRow['targets'] = $targets
        $scopes += $scopeRow
    }
    return @($scopes)
}

function New-CallerGrant {
    param(
        [Parameter(Mandatory = $true)][object]$Case,
        [Parameter(Mandatory = $true)][object]$Matrix,
        [Parameter(Mandatory = $true)][string]$BaseOid,
        [Parameter(Mandatory = $true)][string]$HeadOid,
        [Parameter(Mandatory = $true)][string]$GrantPath,
        [Parameter(Mandatory = $true)][string]$GrantScratch,
        [Parameter(Mandatory = $true)][string]$ToolsDir,
        [Parameter(Mandatory = $true)][hashtable]$ToolPaths
    )
    $ruffCanon = $ToolPaths.ruff_canonical
    $spec = [ordered]@{
        schema = 'aw-swe-plan-runner/1'
        boundary = [string]$Case.boundary
        base = $BaseOid
        head = $HeadOid
        runner = [ordered]@{
            executable = $ruffCanon
            version = [string]$ToolPaths.ruff_version
            digest = $ToolPaths.ruff_digest
        }
        permissions = [ordered]@{
            native = [bool]$Case.permissions.native
            external = [bool]$Case.permissions.external
            model = $false
        }
        scopes = @(New-CallerScopes -Matrix $Matrix -ProfileName ([string]$Case.scope_profile))
        scratch = $GrantScratch
    }
    if ($Case.batch) { $spec['batch'] = [ordered]@{ dirty_paths = [string[]]@($Case.batch) } }

    if ($Case.gate) {
        $gateScript = $ToolPaths.gate_probe
        $gateDigest = Get-Sha256Hex -Path (Get-PlainPath $gateScript)
        $powershellPath = $ToolPaths.powershell_canonical
        $gateText = "schema = 1`n`n[[gates]]`nid = `"caller-gate`"`nargv = [`"$($gateScript.Replace('\','\\'))`", `"--version`"]`n"
        $contractPath = Join-Path (Join-Path (Split-Path -Parent $ToolsDir) 'contracts') "$($Case.id).toml"
        Write-Utf8NoBom -Path $contractPath -Text $gateText
        $contractDigest = (Get-Sha256Hex -Path $contractPath)
        $declaredRule = if ($Case.gate -eq 'empty_offer') { 'DEP-004' } else { 'CFG-002' }
        $applies = if ($Case.gate -eq 'empty_offer') { @('docs/diagrams/**') } else { @() }
        $spec['external'] = [ordered]@{
            contracts = @([ordered]@{
                name = 'caller-gate'
                kind = 'declared_gate'
                revision = $BaseOid
                digest = $contractDigest
                contract_path = [string](ConvertTo-CanonicalPath $contractPath)
                argv = [string[]]@([string]$gateScript, '--version')
                applies = [string[]]@($applies)
                declared_rules = [string[]]@($declaredRule)
                delegate = 'host_bound_trusted'
                timeout_millis = 60000
                output_cap_bytes = 262144
            })
            permitted = @([ordered]@{
                name = 'caller-gate'
                kind = 'declared_gate'
                executable = [string]$powershellPath
                digest = $contractDigest
                executable_digest = $ToolPaths.powershell_digest
                base_oid = $BaseOid
            })
        }
    }
    $text = ($spec | ConvertTo-Json -Depth 14)
    Write-Utf8NoBom -Path $GrantPath -Text $text
    return [pscustomobject]@{ path = $GrantPath; spec = $spec }
}

function Get-PolicySnapshot {
    param(
        [Parameter(Mandatory = $true)][string]$Repo,
        [Parameter(Mandatory = $true)][string]$ContractDir,
        [Parameter(Mandatory = $true)][string]$ReferenceDir
    )
    $snapshot = [ordered]@{}
    $files = @(
        '.swe/policy.toml', 'tools/ruff.lock', 'aw-swe.lock', 'gates.toml',
        'pyrightconfig.json', 'README.md', 'src/app.py', 'src/provider.py',
        'src/consumer.py', 'docs/diagrams/arch.mmd', 'docs/architecture.txt'
    )
    foreach ($name in $files) {
        $path = Join-Path $Repo $name
        if (Test-Path -LiteralPath $path -PathType Leaf) {
            $snapshot["repo/$name"] = Get-Sha256Hex -Path $path
        }
    }
    if (Test-Path -LiteralPath (Join-Path $Repo 'rules')) {
        Get-ChildItem -LiteralPath (Join-Path $Repo 'rules') -File | Sort-Object Name | ForEach-Object {
            $snapshot["repo/rules/$($_.Name)"] = Get-Sha256Hex -Path $_.FullName
        }
    }
    if (Test-Path -LiteralPath $ContractDir) {
        Get-ChildItem -LiteralPath $ContractDir -File | Sort-Object Name | ForEach-Object {
            $snapshot["contracts/$($_.Name)"] = Get-Sha256Hex -Path $_.FullName
        }
    }
    if (Test-Path -LiteralPath $ReferenceDir) {
        Get-ChildItem -LiteralPath $ReferenceDir -File | Sort-Object Name | ForEach-Object {
            $snapshot["reference/$($_.Name)"] = Get-Sha256Hex -Path $_.FullName
        }
    }
    return $snapshot
}

function ConvertTo-DigestMap {
    param([Parameter(Mandatory = $true)]$Snapshot)
    $out = @{}
    foreach ($name in $Snapshot.Keys) { $out[$name] = [string]$Snapshot[$name] }
    return $out
}

function Test-SnapshotEqual {
    param([Parameter(Mandatory = $true)]$Before, [Parameter(Mandatory = $true)]$After)
    $beforeMap = ConvertTo-DigestMap -Snapshot $Before
    $afterMap = ConvertTo-DigestMap -Snapshot $After
    if ($beforeMap.Count -ne $afterMap.Count) { return $false }
    foreach ($name in $beforeMap.Keys) {
        if (-not $afterMap.ContainsKey($name) -or $afterMap[$name] -ne $beforeMap[$name]) { return $false }
    }
    return $true
}
