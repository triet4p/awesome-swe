[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][ValidateSet('state-files','reset','corrupt','forge','lease-generation')][string]$Action,
    [Parameter(Mandatory = $true)][string]$StateRoot
)

$ErrorActionPreference = 'Stop'

function Get-RelativeStateFiles {
    param([Parameter(Mandatory = $true)][string]$Root)
    if (-not (Test-Path -LiteralPath $Root -PathType Container)) { return @() }
    $prefix = [System.IO.Path]::GetFullPath($Root).TrimEnd('\', '/') + [System.IO.Path]::DirectorySeparatorChar
    return @(Get-ChildItem -LiteralPath $Root -File -Recurse -Force | ForEach-Object {
        [System.IO.Path]::GetFullPath($_.FullName).Substring($prefix.Length).Replace('\', '/')
    } | Sort-Object)
}

function Get-FirstRecord {
    param([Parameter(Mandatory = $true)][string]$Root)
    $dir = Join-Path $Root 'records/v1'
    if (-not (Test-Path -LiteralPath $dir -PathType Container)) {
        throw "fault: no records/v1 directory under state root"
    }
    $file = Get-ChildItem -LiteralPath $dir -File -Filter '*.json' | Sort-Object Name | Select-Object -First 1
    if ($null -eq $file) { throw 'fault: no published record to inject into' }
    return $file.FullName
}

function Write-JsonNoBom {
    param([Parameter(Mandatory = $true)][string]$Path, [Parameter(Mandatory = $true)][string]$Text)
    [System.IO.File]::WriteAllText($Path, $Text, [System.Text.UTF8Encoding]::new($false))
}

switch ($Action) {
    'state-files' {
        $files = Get-RelativeStateFiles -Root $StateRoot
        Write-Output ('STATE_FILES=' + $files.Count)
        foreach ($f in $files) { Write-Output ('FILE=' + $f) }
    }
    'reset' {
        if (Test-Path -LiteralPath $StateRoot) { Remove-Item -LiteralPath $StateRoot -Recurse -Force }
        New-Item -ItemType Directory -Path $StateRoot -Force | Out-Null
        Write-Output 'RESET=done'
    }
    'corrupt' {
        $path = Get-FirstRecord -Root $StateRoot
        Write-JsonNoBom -Path $path -Text '{"schema_version":2,"body":{'
        Write-Output ('CORRUPT=' + [System.IO.Path]::GetFileName($path))
    }
    'forge' {
        $path = Get-FirstRecord -Root $StateRoot
        $data = Get-Content -LiteralPath $path -Raw | ConvertFrom-Json
        $data.body.outcome_status = 'forged_pass'
        $data.body.finding_count = 0
        $data.body.blocker_count = 0
        $data.record_digest = '0' * 64
        Write-JsonNoBom -Path $path -Text ($data | ConvertTo-Json -Depth 12 -Compress)
        Write-Output ('FORGED=' + [System.IO.Path]::GetFileName($path))
    }
    'lease-generation' {
        $dir = Join-Path $StateRoot 'leases/v1'
        $lease = Get-ChildItem -LiteralPath $dir -File -Filter '*.json' | Sort-Object Name | Select-Object -First 1
        if ($null -eq $lease) { throw 'lease-generation: no lease state file' }
        $state = Get-Content -LiteralPath $lease.FullName -Raw | ConvertFrom-Json
        Write-Output ('GENERATION=' + [int]$state.generation)
        Write-Output ('TOKEN=' + [string]$state.token.owner_id)
        Write-Output ('STATUS=' + [string]$state.status)
        Write-Output ('RECORD_HASH=' + [string]$state.record_hash)
    }
}
exit 0
