[CmdletBinding()]
param(
    [switch]$Cold,
    [string]$ProjectRoot = ''
)

# Caller-owned declared gate used by both the execution shadow and the
# independent cold reference. It never reads planner output; it consumes the
# stdin context handed to a permitted gate (or --cold for the reference) and
# records a sentinel marker beside its own copy in caller scratch.
$ErrorActionPreference = 'Stop'
$marker = Join-Path $PSScriptRoot 'sentinel-ran.txt'
[System.IO.File]::AppendAllText($marker, "gate-probe$([Environment]::NewLine)", [System.Text.UTF8Encoding]::new($false))

$offered = 0
$files = @()
if (-not $Cold) {
    $stdinText = [Console]::In.ReadToEnd()
    if ($stdinText.Trim().Length -gt 0) {
        try {
            $context = $stdinText | ConvertFrom-Json
            if ($null -ne $context.files) { $files = @($context.files) }
            if ($null -ne $context.offered) { $offered = @($context.offered).Count }
            elseif ($files.Count -gt 0) { $offered = $files.Count }
        } catch {
            $offered = -1
        }
    }
}

$result = [ordered]@{
    schema = 'gate-probe/1'
    status = if ($offered -lt 0) { 'parse_error' } else { 'pass' }
    offered = $offered
    files = @($files | ForEach-Object { if ($_.path) { [string]$_.path } else { [string]$_ } })
    project_root = $ProjectRoot
}
[Console]::Out.Write(($result | ConvertTo-Json -Depth 6 -Compress))
exit 0
