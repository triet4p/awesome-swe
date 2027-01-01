#requires -Version 7.0
<#
.SYNOPSIS
Preview, install, upgrade, disable, roll back, or uninstall the opt-in aw-swe
OMP extension in an explicitly selected OMP user profile (agent directory) or
project.

.DESCRIPTION
The installer writes only inside one managed extension directory:
  user:    <agent-dir>/extensions/aw-swe
  project: <project-root>/.omp/extensions/aw-swe
These are the native OMP extension discovery roots documented for the loader
(an extensions/ directory under the active agent directory, and
<cwd>/.omp/extensions for a project). No OMP config, environment, PATH, Git
hook, Git config, or stable installer file is written.

Every write action requires -Consent. Preview (the default) reports the target,
profile, payload version, planned changes, duplicates, and conflicts without
writing anything. Writes go to payload files only after staging and are tracked
in <install-dir>/aw-swe-inventory.json (paths + SHA-256 + bytes). Uninstall,
disable, rollback, and upgrade remove or replace only inventory-owned files
whose current bytes still match the inventory; modified or unowned files are
preserved and reported. Every target path is canonicalized and containment
checked and reparse points (symlinks/junctions) are refused.

.PARAMETER Action
Preview, Install, Uninstall, Rollback (restore the previous installed version),
Disable (hide the loader entry), or Enable.

.PARAMETER Scope
User (default; OMP agent directory) or Project (project .omp directory).

.PARAMETER AgentDir
Explicit OMP agent directory (for example the directory selected by
PI_CODING_AGENT_DIR or a named profile's agent directory). Defaults to
$env:PI_CODING_AGENT_DIR, then $env:USERPROFILE/.omp/agent.

.PARAMETER ProjectRoot
Project root for -Scope Project; also enables the user/project duplicate check
when given with -Scope User.

.PARAMETER SourceDir
Directory holding the extension index.ts and its relative modules. Defaults to
the directory of this script.

.PARAMETER Consent
Required for every write action. Without it, the report says consent_required
and nothing is written.

.PARAMETER AllowDuplicate
Permits a second copy in the other scope after the duplicate is reported.

.PARAMETER Json
Write one machine-readable aw-swe-omp-install-report/1 JSON object to stdout.

.PARAMETER SimulateInterrupt
Test-only fault injection: exits 70 at a named transaction point to exercise
crash recovery.
#>
[CmdletBinding()]
param(
  [ValidateSet('Preview', 'Install', 'Uninstall', 'Rollback', 'Disable', 'Enable')]
  [string]$Action = 'Preview',
  [ValidateSet('User', 'Project')]
  [string]$Scope = 'User',
  [string]$AgentDir = '',
  [string]$ProjectRoot = '',
  [string]$SourceDir = '',
  [switch]$Consent,
  [switch]$AllowDuplicate,
  [switch]$Json,
  [ValidateSet('after-staging', 'after-journal', 'mid-apply', 'mid-rollback', 'mid-uninstall')]
  [string]$SimulateInterrupt = ''
)

$ErrorActionPreference = 'Stop'

. (Join-Path $PSScriptRoot 'install-extension-core.ps1')

function New-Context {
  $sourceRoot = if ($SourceDir) { [IO.Path]::GetFullPath([Environment]::ExpandEnvironmentVariables($SourceDir)) } else { $PSScriptRoot }
  $payload = Get-SourcePayload $sourceRoot
  if ($Scope -eq 'Project') {
    if ([string]::IsNullOrWhiteSpace($ProjectRoot)) { throw 'usage_error: -ProjectRoot is required for -Scope Project' }
    $baseRoot = [IO.Path]::GetFullPath([Environment]::ExpandEnvironmentVariables($ProjectRoot))
    $profileSource = 'project'
    $relativeInstall = '.omp/extensions/' + $script:ExtensionId
  } else {
    if (-not [string]::IsNullOrWhiteSpace($AgentDir)) {
      $baseRoot = [IO.Path]::GetFullPath([Environment]::ExpandEnvironmentVariables($AgentDir))
      $profileSource = 'explicit'
    } elseif (-not [string]::IsNullOrWhiteSpace($env:PI_CODING_AGENT_DIR)) {
      $baseRoot = [IO.Path]::GetFullPath($env:PI_CODING_AGENT_DIR)
      $profileSource = 'PI_CODING_AGENT_DIR'
    } else {
      if ([string]::IsNullOrWhiteSpace($env:USERPROFILE)) { throw 'usage_error: -AgentDir is required when USERPROFILE is unavailable' }
      $baseRoot = [IO.Path]::GetFullPath((Join-Path $env:USERPROFILE '.omp/agent'))
      $profileSource = 'default'
    }
    $relativeInstall = 'extensions/' + $script:ExtensionId
  }
  $installDir = Resolve-ScopedPath $baseRoot $relativeInstall
  $extensionsRoot = Split-Path -Parent $installDir
  $duplicate = [ordered]@{ checked = $false; scope = $null; target = $null; present = $false; owned = $false }
  $otherBase = $null
  $otherScope = $null
  if ($Scope -eq 'User' -and -not [string]::IsNullOrWhiteSpace($ProjectRoot)) {
    $otherBase = [IO.Path]::GetFullPath([Environment]::ExpandEnvironmentVariables($ProjectRoot))
    $otherScope = 'project'
  } elseif ($Scope -eq 'Project') {
    if (-not [string]::IsNullOrWhiteSpace($AgentDir)) {
      $otherBase = [IO.Path]::GetFullPath([Environment]::ExpandEnvironmentVariables($AgentDir))
    } elseif (-not [string]::IsNullOrWhiteSpace($env:PI_CODING_AGENT_DIR)) {
      $otherBase = [IO.Path]::GetFullPath($env:PI_CODING_AGENT_DIR)
    }
    $otherScope = 'user'
  }
  if ($null -ne $otherBase) {
    $otherInstall = if ($otherScope -eq 'project') {
      Join-Path $otherBase ('.omp/extensions/' + $script:ExtensionId)
    } else {
      Join-Path $otherBase ('extensions/' + $script:ExtensionId)
    }
    $otherFull = [IO.Path]::GetFullPath($otherInstall)
    if (-not $otherFull.Equals($installDir, [StringComparison]::OrdinalIgnoreCase)) {
      $duplicate.checked = $true
      $duplicate.scope = $otherScope
      $duplicate.target = $otherFull
      $otherRoot = Split-Path -Parent $otherFull
      $alternate = @((Join-Path $otherRoot ($script:ExtensionId + '.ts')), (Join-Path $otherRoot ($script:ExtensionId + '.js')))
      $hasAlternate = $false
      foreach ($candidate in $alternate) {
        if ([IO.File]::Exists($candidate) -or (Test-IsDirectory $candidate) -or (Test-IsReparsePoint $candidate)) { $hasAlternate = $true }
      }
      if ((Test-IsDirectory $otherFull) -or [IO.File]::Exists($otherFull) -or (Test-IsReparsePoint $otherFull) -or $hasAlternate) {
        $duplicate.present = $true
      }
      if ($duplicate.present -and (Test-IsDirectory $otherFull) -and -not (Test-IsReparsePoint $otherFull)) {
        $otherInv = Join-Path $otherFull $script:InventoryFileName
        if (Test-RegularFile $otherInv) {
          try {
            $parsed = Get-Content -LiteralPath $otherInv -Raw | ConvertFrom-Json
            if ($null -eq (Test-InventoryObject $parsed $otherFull)) { $duplicate.owned = $true }
          } catch { }
        }
      }
    }
  }
  return @{
    Action = $Action; Scope = $Scope; BaseRoot = $baseRoot; ProfileSource = $profileSource
    ExtensionsRoot = $extensionsRoot; InstallDir = $installDir; StateDir = (Resolve-ScopedPath $installDir $script:StateDirName)
    SourceRoot = $sourceRoot; Payload = $payload
    Consent = [bool]$Consent; AllowDuplicate = [bool]$AllowDuplicate; Json = [bool]$Json
    SimulateInterrupt = $SimulateInterrupt; Duplicate = $duplicate
  }
}

function Get-UnownedEntries($Ctx, $Inventory) {
  $names = @()
  if (-not (Test-IsDirectory $Ctx.InstallDir) -or (Test-IsReparsePoint $Ctx.InstallDir)) { return $names }
  $known = @{}
  if ($null -ne $Inventory) {
    foreach ($file in @($Inventory.files)) { $known[([string]$file.path).Split('/')[0]] = $true }
  }
  foreach ($name in $script:ReservedNames) { $known[$name] = $true }
  foreach ($item in [IO.Directory]::EnumerateFileSystemEntries($Ctx.InstallDir)) {
    $name = [IO.Path]::GetFileName($item)
    if (-not $known.ContainsKey($name)) { $names += $name }
  }
  return @($names | Sort-Object)
}

function Get-PendingJournal($Ctx) {
  $result = @{ present = $false; journal = $null; error = $null }
  try { $path = Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/journal.json') } catch {
    if ($_.Exception.Message -like 'reparse_point_refused*') { $result.error = 'journal is a reparse point' }
    return $result
  }
  if (Test-IsReparsePoint $path) { $result.error = 'journal is a reparse point'; return $result }
  if (-not [IO.File]::Exists($path)) { return $result }
  try { $journal = Get-Content -LiteralPath $path -Raw | ConvertFrom-Json } catch { $result.error = 'json'; return $result }
  if ([string]$journal.schema -ne $script:JournalSchema -or
      @('install', 'upgrade', 'rollback', 'uninstall', 'disable', 'enable') -notcontains [string]$journal.operation) {
    $result.error = 'schema'
    return $result
  }
  $result.present = $true
  $result.journal = $journal
  return $result
}

function Get-ForeignEntries($Ctx) {
  $entries = @()
  foreach ($name in @(($script:ExtensionId + '.ts'), ($script:ExtensionId + '.js'))) {
    $path = Join-Path $Ctx.ExtensionsRoot $name
    if ([IO.File]::Exists($path) -or (Test-IsDirectory $path) -or (Test-IsReparsePoint $path)) { $entries += $name }
  }
  return $entries
}

function Get-InstallPlan($Ctx, $InvState, $States) {
  $payloadMap = @{}
  foreach ($file in $Ctx.Payload.files) { $payloadMap[[string]$file.path] = $file }
  $invMap = @{}
  if ($InvState.present) { foreach ($file in @($InvState.inventory.files)) { $invMap[[string]$file.path] = $file } }
  $add = @(); $update = @(); $remove = @(); $keep = @()
  foreach ($file in $Ctx.Payload.files) {
    if ($invMap.ContainsKey($file.path)) {
      if ([string]$invMap[$file.path].sha256 -eq $file.sha256) { $keep += $file.path } else { $update += $file.path }
    } else { $add += $file.path }
  }
  foreach ($path in $invMap.Keys) { if (-not $payloadMap.ContainsKey($path)) { $remove += $path } }
  $add = @($add | Sort-Object); $update = @($update | Sort-Object); $remove = @($remove | Sort-Object); $keep = @($keep | Sort-Object)
  $conflicts = [System.Collections.Generic.List[object]]::new()
  $addConflict = {
    param([string]$Code, [string]$Path, [string]$Detail)
    $entry = [ordered]@{ code = $Code }
    if ($Path) { $entry['path'] = $Path }
    if ($Detail) { $entry['detail'] = $Detail }
    $conflicts.Add($entry)
  }
  if ($InvState.error) { & $addConflict 'inventory_invalid' '' $InvState.error }
  if (-not (Test-IsDirectory $Ctx.InstallDir) -and ([IO.File]::Exists($Ctx.InstallDir) -or (Test-IsReparsePoint $Ctx.InstallDir))) {
    & $addConflict 'destination_not_directory' '' 'managed destination exists as a non-directory'
  }
  if ($InvState.present -and -not $InvState.error) {
    foreach ($state in $States) {
      if ($state.state -eq 'modified') { & $addConflict 'modified_files' $state.path '' }
      elseif ($state.state -eq 'both_present' -or $state.state -eq 'misplaced') { & $addConflict 'entry_conflict' $state.path '' }
      elseif ($state.state -eq 'missing') { & $addConflict 'missing_files' $state.path '' }
      elseif ($state.state -eq 'unsafe') { & $addConflict 'unsafe_path' $state.path '' }
    }
    foreach ($file in $Ctx.Payload.files) {
      if ($invMap.ContainsKey($file.path)) { continue }
      try { $target = Get-PlacementPath $Ctx $file.path $false } catch { & $addConflict 'unsafe_path' $file.path ''; continue }
      if ([IO.File]::Exists($target) -or (Test-IsDirectory $target) -or (Test-IsReparsePoint $target)) { & $addConflict 'foreign_target' $file.path '' }
    }
  } elseif (-not $InvState.present -and -not $InvState.error) {
    foreach ($file in $Ctx.Payload.files) {
      try { $target = Get-PlacementPath $Ctx $file.path $false } catch { & $addConflict 'unsafe_path' $file.path ''; continue }
      if ([IO.File]::Exists($target) -or (Test-IsDirectory $target) -or (Test-IsReparsePoint $target)) { & $addConflict 'foreign_target' $file.path '' }
    }
    foreach ($reserved in @('package.json', 'index.js')) {
      try { $target = Resolve-ScopedPath $Ctx.InstallDir $reserved } catch { continue }
      if ([IO.File]::Exists($target) -or (Test-IsDirectory $target) -or (Test-IsReparsePoint $target)) { & $addConflict 'foreign_entry' $reserved '' }
    }
  }
  foreach ($entry in (Get-ForeignEntries $Ctx)) { & $addConflict 'foreign_entry' $entry '' }
  if ($Ctx.Duplicate.checked -and $Ctx.Duplicate.present -and -not $Ctx.AllowDuplicate) {
    $conflicts.Add([ordered]@{ code = 'duplicate_destination'; scope = $Ctx.Duplicate.scope; target = $Ctx.Duplicate.target })
  }
  $conflictList = @($conflicts)
  $allPresent = @($States | Where-Object { $_.state -ne 'present' }).Count -eq 0
  $kind = 'fresh'
  if ($InvState.error) { $kind = 'conflict' }
  elseif ($InvState.present) {
    if ($add.Count -eq 0 -and $update.Count -eq 0 -and $remove.Count -eq 0 -and $allPresent) {
      $kind = if ([bool]$InvState.inventory.disabled) { 'enable' } else { 'idempotent' }
    } else { $kind = 'upgrade' }
  }
  return @{ kind = $kind; add = $add; update = $update; remove = $remove; keep = $keep; conflicts = $conflictList; all_present = $allPresent }
}

function Invoke-InstallAction($Ctx, $Report, $InvState, $States) {
  $plan = Get-InstallPlan $Ctx $InvState $States
  $Report.plan = [ordered]@{ kind = $plan.kind; add = @($plan.add); update = @($plan.update); remove = @($plan.remove); keep = @($plan.keep) }
  $Report.conflicts = @($plan.conflicts)
  if ($plan.conflicts.Count -gt 0) { $Report.status = 'conflict'; $Report.exit_code = 3; return }
  if ($plan.kind -eq 'idempotent') {
    $Report.status = 'already_installed'; $Report.exit_code = 0; $Report.writes_performed = $false
    return
  }
  $before = if ($InvState.present) { $InvState.inventory } else { $null }
  $payloadUnchanged = $InvState.present -and $plan.add.Count -eq 0 -and $plan.update.Count -eq 0 -and $plan.remove.Count -eq 0
  $newBackupSlot = $null
  if ($null -ne $before) {
    if ($payloadUnchanged) {
      $newBackupSlot = $before.backup_slot
    } else {
      $newBackupSlot = if ([string]$before.backup_slot -eq 'a') { 'b' } else { 'a' }
    }
  }
  $after = New-InventoryObject $Ctx $Ctx.Payload.files $false $newBackupSlot $before
  $journalWritten = $false
  try {
    Ensure-Directory $Ctx.StateDir
    if ($null -ne $before) { Copy-BeforeSnapshot $Ctx $before }
    if ($null -ne $before -and -not $payloadUnchanged) {
      $slotInfo = Get-BackupSlotInfo $Ctx ([string]$newBackupSlot)
      $oldCandidates = @{}
      foreach ($file in @($before.files)) { $oldCandidates[[string]$file.path] = $true }
      $oldCandidates[$script:InventoryFileName] = $true
      $oldExpected = @{}
      if ($null -ne $slotInfo.inventory) { foreach ($file in @($slotInfo.inventory.files)) { $oldCandidates[[string]$file.path] = $true; $oldExpected[[string]$file.path] = [string]$file.sha256 } }
      $null = Clear-BackupSlot $Ctx ([string]$newBackupSlot) $oldCandidates $oldExpected
      $slotDir = Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/backup-' + $newBackupSlot)
      $slotFilesDir = Join-Path $slotDir 'files'
      Ensure-Directory $slotFilesDir
      foreach ($file in @($before.files)) {
        $source = Get-PlacementPath $Ctx ([string]$file.path) ([bool]$before.disabled)
        $destination = Resolve-ScopedPath $slotFilesDir ([string]$file.path)
        Ensure-Directory (Split-Path -Parent $destination)
        [IO.File]::Copy($source, $destination, $true)
        if ((Get-FileSha256 $destination) -ne [string]$file.sha256) { throw "backup_verify_failed: $($file.path)" }
      }
      Write-JsonAtomic $Ctx ($script:StateDirName + '/backup-' + $newBackupSlot + '/inventory.json') $before
    }
    $staged = Stage-Files $Ctx $Ctx.Payload.files $Ctx.SourceRoot
    if ($Ctx.SimulateInterrupt -eq 'after-staging') { [Environment]::Exit(70) }
    $journal = [ordered]@{
      schema = $script:JournalSchema
      operation = if ($null -eq $before) { 'install' } else { 'upgrade' }
      before_inventory = $before
      after_inventory = $after
      after_payload = @($Ctx.Payload.files)
      before_root_entry_present = (Test-RegularFile (Resolve-ScopedPath $Ctx.InstallDir 'index.ts'))
      before_disabled_entry_present = (Test-RegularFile (Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/disabled-index.ts')))
    }
    Write-JsonAtomic $Ctx ($script:StateDirName + '/journal.json') $journal
    $journalWritten = $true
    if ($Ctx.SimulateInterrupt -eq 'after-journal') { [Environment]::Exit(70) }
    $interrupt = if ($Ctx.SimulateInterrupt -eq 'mid-apply') { 'mid-apply' } else { '' }
    $null = Invoke-ApplyPlacements $Ctx $before $after $staged $interrupt
    Write-JsonAtomic $Ctx $script:InventoryFileName $after
  } catch {
    if ($journalWritten) {
      $pending = Get-PendingJournal $Ctx
      if ($pending.present) { $recovered = Resolve-PendingJournal $Ctx $pending.journal; $Report.recovered = $recovered }
    } else {
      Invoke-OrphanCleanup $Ctx
    }
    throw
  }
  $journalPath = Join-Path $Ctx.StateDir 'journal.json'
  if (Test-RegularFile $journalPath) { [IO.File]::Delete($journalPath) }
  $known = @{}
  foreach ($file in @($after.files)) { $known[[string]$file.path] = $true }
  foreach ($file in @($Ctx.Payload.files)) { $known[[string]$file.path] = $true }
  Clear-ScratchDir $Ctx 'staging' @($known.Keys)
  Clear-ScratchDir $Ctx 'tx-backup' @($known.Keys)
  foreach ($slot in @('a', 'b')) {
    if ($slot -eq $newBackupSlot) { continue }
    $slotInfo = Get-BackupSlotInfo $Ctx $slot
    $candidates = @{}
    foreach ($key in $known.Keys) { $candidates[$key] = $true }
    $candidates[$script:InventoryFileName] = $true
    $expected = @{}
    if ($null -ne $slotInfo.inventory) { foreach ($file in @($slotInfo.inventory.files)) { $candidates[[string]$file.path] = $true; $expected[[string]$file.path] = [string]$file.sha256 } }
    $null = Clear-BackupSlot $Ctx $slot $candidates $expected
  }
  Remove-KnownTempFiles $Ctx
  Remove-EmptyDirectory $Ctx.StateDir
  $Report.status = if ($null -eq $before) { 'installed' } else { 'upgraded' }
  $Report.exit_code = 0
  $Report.writes_performed = $true
  $Report.written = @($Ctx.Payload.files | ForEach-Object { [string]$_.path })
  $Report.removed = @($plan.remove)
  $Report.installed = $true
  $Report.disabled = $false
  $Report.version = [string]$Ctx.Payload.sha256
  $Report.backup_available = ($null -ne $newBackupSlot)
  if ($Ctx.Duplicate.present -and $Ctx.AllowDuplicate) { $Report.notes += 'duplicate_allowed' }
}

function Invoke-UninstallAction($Ctx, $Report, $InvState, $States) {
  if (-not $InvState.present) {
    if ($InvState.error) { $Report.conflicts = @([ordered]@{ code = 'inventory_invalid'; detail = $InvState.error }); $Report.status = 'conflict'; $Report.exit_code = 3; return }
    $Report.status = 'not_installed'; $Report.exit_code = 0; $Report.writes_performed = $false; return
  }
  $unsafe = @($States | Where-Object { $_.state -eq 'unsafe' })
  if ($unsafe.Count -gt 0) {
    $Report.conflicts = @($unsafe | ForEach-Object { [ordered]@{ code = 'unsafe_path'; path = $_.path } })
    $Report.status = 'conflict'; $Report.exit_code = 3; return
  }
  $before = $InvState.inventory
  Ensure-Directory $Ctx.StateDir
  $journal = [ordered]@{ schema = $script:JournalSchema; operation = 'uninstall'; before_inventory = $before; after_inventory = $null; after_payload = @() }
  Write-JsonAtomic $Ctx ($script:StateDirName + '/journal.json') $journal
  $interrupt = if ($Ctx.SimulateInterrupt -eq 'mid-uninstall') { 'mid-uninstall' } else { '' }
  $completed = Complete-Uninstall $Ctx $before $interrupt
  $Report.removed = @($completed.removed)
  $Report.preserved_modified = @($completed.preserved_modified)
  $Report.preserved_unsafe = @($completed.preserved_unsafe)
  $Report.preserved_unowned = @($completed.preserved_unowned)
  $Report.notes += @($completed.notes)
  $Report.installed = $false
  $Report.disabled = $null
  $Report.backup_available = $false
  $Report.writes_performed = $true
  $Report.status = if ($Report.preserved_modified.Count -gt 0 -or $Report.preserved_unsafe.Count -gt 0 -or $Report.preserved_unowned.Count -gt 0) { 'uninstalled_with_preserved' } else { 'uninstalled' }
  $Report.exit_code = 0
}

function Invoke-RollbackAction($Ctx, $Report, $InvState, $States) {
  if (-not $InvState.present) {
    if ($InvState.error) { $Report.conflicts = @([ordered]@{ code = 'inventory_invalid'; detail = $InvState.error }); $Report.status = 'conflict'; $Report.exit_code = 3; return }
    $Report.status = 'not_installed'; $Report.exit_code = 4; return
  }
  $slot = $InvState.inventory.backup_slot
  if ($null -eq $slot) { $Report.status = 'no_backup'; $Report.exit_code = 4; return }
  $conflicts = @()
  foreach ($state in $States) {
    if ($state.state -eq 'modified') { $conflicts += [ordered]@{ code = 'modified_files'; path = $state.path } }
    elseif ($state.state -eq 'unsafe') { $conflicts += [ordered]@{ code = 'unsafe_path'; path = $state.path } }
    elseif ($state.state -eq 'both_present' -or $state.state -eq 'misplaced') { $conflicts += [ordered]@{ code = 'entry_conflict'; path = $state.path } }
  }
  $slotInfo = Get-BackupSlotInfo $Ctx ([string]$slot)
  $backupInv = $slotInfo.inventory
  if (-not $slotInfo.present -or $null -eq $backupInv) {
    $conflicts += [ordered]@{ code = 'backup_corrupt'; detail = [string]$slotInfo.error }
  } else {
    foreach ($file in @($backupInv.files)) {
      try { $source = Resolve-ScopedPath $slotInfo.filesDir ([string]$file.path) } catch { $conflicts += [ordered]@{ code = 'backup_corrupt'; path = [string]$file.path }; continue }
      if (-not (Test-RegularFile $source) -or (Get-FileSha256 $source) -ne [string]$file.sha256) {
        $conflicts += [ordered]@{ code = 'backup_corrupt'; path = [string]$file.path }
      }
    }
    $currentMap = @{}; foreach ($file in @($InvState.inventory.files)) { $currentMap[[string]$file.path] = $file }
    foreach ($file in @($backupInv.files)) {
      $path = [string]$file.path
      if ($currentMap.ContainsKey($path)) { continue }
      try { $target = Get-PlacementPath $Ctx $path ([bool]$backupInv.disabled) } catch { $conflicts += [ordered]@{ code = 'unsafe_path'; path = $path }; continue }
      if ([IO.File]::Exists($target) -or (Test-IsDirectory $target) -or (Test-IsReparsePoint $target)) { $conflicts += [ordered]@{ code = 'foreign_target'; path = $path } }
    }
  }
  if ($conflicts.Count -gt 0) { $Report.conflicts = @($conflicts); $Report.status = 'conflict'; $Report.exit_code = 3; return }
  $now = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ')
  $after = Copy-InventoryShape $backupInv ([bool]$backupInv.disabled) $null $now
  $after.scope = [string]$Ctx.Scope
  $after.destination = [string]$Ctx.InstallDir
  $before = $InvState.inventory
  $journalWritten = $false
  try {
    Ensure-Directory $Ctx.StateDir
    Copy-BeforeSnapshot $Ctx $before
    $staged = Stage-Files $Ctx @($backupInv.files) $slotInfo.filesDir
    $journal = [ordered]@{
      schema = $script:JournalSchema; operation = 'rollback'; before_inventory = $before; after_inventory = $after; after_payload = @($backupInv.files)
      before_root_entry_present = (Test-RegularFile (Resolve-ScopedPath $Ctx.InstallDir 'index.ts'))
      before_disabled_entry_present = (Test-RegularFile (Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/disabled-index.ts')))
    }
    Write-JsonAtomic $Ctx ($script:StateDirName + '/journal.json') $journal
    $journalWritten = $true
    $interrupt = if ($Ctx.SimulateInterrupt -eq 'mid-rollback') { 'mid-rollback' } else { '' }
    $null = Invoke-ApplyPlacements $Ctx $before $after $staged $interrupt
    Write-JsonAtomic $Ctx $script:InventoryFileName $after
  } catch {
    if ($journalWritten) {
      $pending = Get-PendingJournal $Ctx
      if ($pending.present) { $recovered = Resolve-PendingJournal $Ctx $pending.journal; $Report.recovered = $recovered }
    } else {
      Invoke-OrphanCleanup $Ctx
    }
    throw
  }
  $journalPath = Join-Path $Ctx.StateDir 'journal.json'
  if (Test-RegularFile $journalPath) { [IO.File]::Delete($journalPath) }
  $known = @{}
  foreach ($file in @($after.files)) { $known[[string]$file.path] = $true }
  foreach ($file in @($backupInv.files)) { $known[[string]$file.path] = $true }
  Clear-ScratchDir $Ctx 'staging' @($known.Keys)
  Clear-ScratchDir $Ctx 'tx-backup' @($known.Keys)
  $knownPaths = @($known.Keys)
  $null = Clear-AllBackupSlots $Ctx $knownPaths
  Remove-KnownTempFiles $Ctx
  Remove-EmptyDirectory $Ctx.StateDir
  $Report.status = 'rolled_back'
  $Report.exit_code = 0
  $Report.writes_performed = $true
  $Report.version = [string]$after.version
  $Report.payload = @($after.files)
  $Report.written = @($after.files | ForEach-Object { [string]$_.path })
  $Report.removed = @($before.files | ForEach-Object { [string]$_.path } | Where-Object { $r = $_; -not ($known.ContainsKey($r) -and @($after.files | Where-Object { $_.path -eq $r }).Count -gt 0) })
  $Report.installed = $true
  $Report.disabled = [bool]$after.disabled
  $Report.backup_available = $false
  $Report.preserved_unowned = @(Get-UnownedEntries $Ctx $after)
}

function Invoke-DisableAction($Ctx, $Report, $InvState, $States) {
  if (-not $InvState.present) {
    if ($InvState.error) { $Report.conflicts = @([ordered]@{ code = 'inventory_invalid'; detail = $InvState.error }); $Report.status = 'conflict'; $Report.exit_code = 3; return }
    $Report.status = 'not_installed'; $Report.exit_code = 0; return
  }
  if ([bool]$InvState.inventory.disabled) { $Report.status = 'already_disabled'; $Report.exit_code = 0; $Report.writes_performed = $false; return }
  $entry = @($States | Where-Object { $_.path -eq 'index.ts' })[0]
  if ($entry.state -eq 'unsafe') { $Report.conflicts = @([ordered]@{ code = 'unsafe_path'; path = 'index.ts' }); $Report.status = 'conflict'; $Report.exit_code = 3; return }
  if ($entry.state -eq 'both_present' -or $entry.state -eq 'misplaced') { $Report.conflicts = @([ordered]@{ code = 'entry_conflict'; path = 'index.ts' }); $Report.status = 'conflict'; $Report.exit_code = 3; return }
  if ($entry.state -eq 'modified') { $Report.conflicts = @([ordered]@{ code = 'modified_files'; path = 'index.ts' }); $Report.status = 'conflict'; $Report.exit_code = 3; return }
  if ($entry.state -ne 'present') { $Report.conflicts = @([ordered]@{ code = 'entry_missing'; path = 'index.ts' }); $Report.status = 'conflict'; $Report.exit_code = 3; return }
  $now = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ')
  $after = Copy-InventoryShape $InvState.inventory $true $InvState.inventory.backup_slot $now
  $root = Get-PlacementPath $Ctx 'index.ts' $false
  $disabled = Get-PlacementPath $Ctx 'index.ts' $true
  if ((Test-IsReparsePoint $disabled) -or (Test-IsDirectory $disabled) -or [IO.File]::Exists($disabled)) {
    $Report.conflicts = @([ordered]@{ code = 'entry_conflict'; path = 'index.ts' }); $Report.status = 'conflict'; $Report.exit_code = 3; return
  }
  Ensure-Directory $Ctx.StateDir
  $journal = [ordered]@{ schema = $script:JournalSchema; operation = 'disable'; before_inventory = $InvState.inventory; after_inventory = $after; after_payload = @() }
  Write-JsonAtomic $Ctx ($script:StateDirName + '/journal.json') $journal
  Move-FileWithRetry $root $disabled $false
  Write-JsonAtomic $Ctx $script:InventoryFileName $after
  $journalPath = Join-Path $Ctx.StateDir 'journal.json'
  if (Test-RegularFile $journalPath) { [IO.File]::Delete($journalPath) }
  Remove-KnownTempFiles $Ctx
  Remove-EmptyDirectory $Ctx.StateDir
  $Report.status = 'disabled'
  $Report.exit_code = 0
  $Report.writes_performed = $true
  $Report.written = @('index.ts')
  $Report.disabled = $true
  $Report.notes += 'loader_entry_moved_to_managed_state'
}

function Invoke-EnableAction($Ctx, $Report, $InvState, $States) {
  if (-not $InvState.present) {
    if ($InvState.error) { $Report.conflicts = @([ordered]@{ code = 'inventory_invalid'; detail = $InvState.error }); $Report.status = 'conflict'; $Report.exit_code = 3; return }
    $Report.status = 'not_installed'; $Report.exit_code = 0; return
  }
  if (-not [bool]$InvState.inventory.disabled) { $Report.status = 'already_enabled'; $Report.exit_code = 0; $Report.writes_performed = $false; return }
  $entry = @($States | Where-Object { $_.path -eq 'index.ts' })[0]
  if ($entry.state -eq 'unsafe') { $Report.conflicts = @([ordered]@{ code = 'unsafe_path'; path = 'index.ts' }); $Report.status = 'conflict'; $Report.exit_code = 3; return }
  if ($entry.state -eq 'both_present' -or $entry.state -eq 'misplaced') { $Report.conflicts = @([ordered]@{ code = 'entry_conflict'; path = 'index.ts' }); $Report.status = 'conflict'; $Report.exit_code = 3; return }
  if ($entry.state -eq 'modified') { $Report.conflicts = @([ordered]@{ code = 'modified_files'; path = 'index.ts' }); $Report.status = 'conflict'; $Report.exit_code = 3; return }
  $root = Get-PlacementPath $Ctx 'index.ts' $false
  if (Test-IsReparsePoint $root) { $Report.conflicts = @([ordered]@{ code = 'unsafe_path'; path = 'index.ts' }); $Report.status = 'conflict'; $Report.exit_code = 3; return }
  if ([IO.File]::Exists($root) -or (Test-IsDirectory $root)) { $Report.conflicts = @([ordered]@{ code = 'entry_conflict'; path = 'index.ts' }); $Report.status = 'conflict'; $Report.exit_code = 3; return }
  if ($entry.state -ne 'present') { $Report.conflicts = @([ordered]@{ code = 'entry_missing'; path = 'index.ts' }); $Report.status = 'conflict'; $Report.exit_code = 3; return }
  $disabled = Get-PlacementPath $Ctx 'index.ts' $true
  $now = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ')
  $after = Copy-InventoryShape $InvState.inventory $false $InvState.inventory.backup_slot $now
  $journal = [ordered]@{ schema = $script:JournalSchema; operation = 'enable'; before_inventory = $InvState.inventory; after_inventory = $after; after_payload = @() }
  Write-JsonAtomic $Ctx ($script:StateDirName + '/journal.json') $journal
  Move-FileWithRetry $disabled $root $false
  Write-JsonAtomic $Ctx $script:InventoryFileName $after
  $journalPath = Join-Path $Ctx.StateDir 'journal.json'
  if (Test-RegularFile $journalPath) { [IO.File]::Delete($journalPath) }
  Remove-KnownTempFiles $Ctx
  Remove-EmptyDirectory $Ctx.StateDir
  $Report.status = 'enabled'
  $Report.exit_code = 0
  $Report.writes_performed = $true
  $Report.written = @('index.ts')
  $Report.disabled = $false
}

function New-Report($Ctx, [string]$ActionName) {
  return [ordered]@{
    schema = $script:ReportSchema
    action = $ActionName
    status = 'error'
    exit_code = 1
    scope = if ($null -ne $Ctx) { [string]$Ctx.Scope } else { $null }
    profile = if ($null -ne $Ctx) { [string]$Ctx.BaseRoot } else { $null }
    profile_source = if ($null -ne $Ctx) { [string]$Ctx.ProfileSource } else { $null }
    target = if ($null -ne $Ctx) { [string]$Ctx.InstallDir } else { $null }
    source = if ($null -ne $Ctx) { [string]$Ctx.SourceRoot } else { $null }
    version = if ($null -ne $Ctx) { [string]$Ctx.Payload.sha256 } else { $null }
    payload_sha256 = if ($null -ne $Ctx) { [string]$Ctx.Payload.sha256 } else { $null }
    installed = $false
    disabled = $null
    backup_available = $false
    payload = if ($null -ne $Ctx) { @($Ctx.Payload.files) } else { @() }
    plan = $null
    conflicts = @()
    preserved_modified = @()
    preserved_unowned = @()
    preserved_unsafe = @()
    removed = @()
    written = @()
    notes = @()
    duplicate_check = if ($null -ne $Ctx) { $Ctx.Duplicate } else { $null }
    pending_transaction = $null
    recovered = $null
    writes_performed = $false
  }
}

function Write-Report($Report) {
  if ($Json) {
    Write-Output ($Report | ConvertTo-Json -Depth 12)
    return
  }
  Write-Output 'aw-swe OMP extension install'
  Write-Output ("action: {0}" -f $Report.action)
  Write-Output ("status: {0}" -f $Report.status)
  Write-Output ("scope: {0}" -f $Report.scope)
  Write-Output ("profile: {0} ({1})" -f $Report.profile, $Report.profile_source)
  Write-Output ("target: {0}" -f $Report.target)
  Write-Output ("source: {0}" -f $Report.source)
  Write-Output ("version: {0}" -f $Report.version)
  Write-Output ("installed: {0}; disabled: {1}; backup_available: {2}" -f $Report.installed, $Report.disabled, $Report.backup_available)
  if ($null -ne $Report.plan) {
    Write-Output ("plan: {0} (add={1}; update={2}; remove={3}; keep={4})" -f $Report.plan.kind, @($Report.plan.add).Count, @($Report.plan.update).Count, @($Report.plan.remove).Count, @($Report.plan.keep).Count)
  }
  if (@($Report.conflicts).Count -gt 0) {
    Write-Output 'conflicts:'
    foreach ($conflict in @($Report.conflicts)) {
      $extra = @()
      if ($conflict.path) { $extra += ("path={0}" -f $conflict.path) }
      if ($conflict.detail) { $extra += ("detail={0}" -f $conflict.detail) }
      if ($conflict.scope) { $extra += ("scope={0}" -f $conflict.scope) }
      if ($conflict.target) { $extra += ("target={0}" -f $conflict.target) }
      Write-Output ("- {0} {1}" -f $conflict.code, ($extra -join ' '))
    }
  } else {
    Write-Output 'conflicts: none'
  }
  if (@($Report.preserved_modified).Count -gt 0) { Write-Output ("preserved_modified: {0}" -f (@($Report.preserved_modified) -join ', ')) }
  if (@($Report.preserved_unowned).Count -gt 0) { Write-Output ("preserved_unowned: {0}" -f (@($Report.preserved_unowned) -join ', ')) }
  if (@($Report.preserved_unsafe).Count -gt 0) { Write-Output ("preserved_unsafe: {0}" -f (@($Report.preserved_unsafe) -join ', ')) }
  if (@($Report.notes).Count -gt 0) { Write-Output ("notes: {0}" -f (@($Report.notes) -join '; ')) }
  if ($null -ne $Report.pending_transaction) {
    Write-Output ("pending_transaction: {0} ({1})" -f $Report.pending_transaction.operation, $Report.pending_transaction.recovery)
  }
  if ($null -ne $Report.recovered) {
    Write-Output ("recovered: {0} -> {1}" -f $Report.recovered.operation, $Report.recovered.outcome)
  }
  Write-Output ("writes_performed: {0}" -f $Report.writes_performed)
  if (-not $Report.writes_performed -and $Action -ne 'Preview' -and $Report.exit_code -eq 0) { Write-Output 'no files were written' }
}

function Invoke-Main {
  $ctx = $null
  $report = $null
  try {
    $ctx = New-Context
    $report = New-Report $ctx $Action
    $pending = Get-PendingJournal $ctx
    if ($pending.error) {
      $report.conflicts = @([ordered]@{ code = 'journal_invalid'; detail = $pending.error })
      $report.status = 'conflict'; $report.exit_code = 3
      return $report
    }
    if ($pending.present -and $Action -eq 'Preview') {
      $report.pending_transaction = [ordered]@{ operation = [string]$pending.journal.operation; recovery = 'next write action restores or completes the previous transaction' }
    }
    $invState = Get-InventoryState $ctx
    $states = Get-OwnedStates $ctx $invState.inventory
    $report.installed = [bool]$invState.present
    if ($invState.present) {
      $report.disabled = [bool]$invState.inventory.disabled
      if ($null -ne $invState.inventory.backup_slot) {
        $slotInfo = Get-BackupSlotInfo $ctx ([string]$invState.inventory.backup_slot)
        $report.backup_available = [bool]$slotInfo.present -and $null -ne $slotInfo.inventory
      }
    }
    if ($Action -eq 'Preview') {
      $plan = Get-InstallPlan $ctx $invState $states
      $report.plan = [ordered]@{ kind = $plan.kind; add = @($plan.add); update = @($plan.update); remove = @($plan.remove); keep = @($plan.keep) }
      $report.conflicts = @($plan.conflicts)
      $report.status = if ($plan.conflicts.Count -gt 0) { 'preview_conflict' } else { 'preview' }
      $report.exit_code = 0
      return $report
    }
    if (-not $ctx.Consent) {
      $plan = Get-InstallPlan $ctx $invState $states
      $report.plan = [ordered]@{ kind = $plan.kind; add = @($plan.add); update = @($plan.update); remove = @($plan.remove); keep = @($plan.keep) }
      $report.conflicts = @($plan.conflicts)
      $report.status = 'consent_required'
      $report.exit_code = 2
      return $report
    }
    if ($pending.present) {
      $recovered = Resolve-PendingJournal $ctx $pending.journal
      $report.recovered = $recovered
      $report.notes += @($recovered.notes)
      if (@($recovered.conflicts).Count -gt 0) {
        $report.conflicts = @($recovered.conflicts | ForEach-Object { [ordered]@{ code = 'recovery_conflict'; detail = [string]$_ } })
        $report.status = 'conflict'; $report.exit_code = 3
        return $report
      }
    } else {
      Invoke-OrphanCleanup $ctx
    }
    $invState = Get-InventoryState $ctx
    $states = Get-OwnedStates $ctx $invState.inventory
    $report.installed = [bool]$invState.present
    if ($invState.present -and -not $invState.error) {
      $report.disabled = [bool]$invState.inventory.disabled
      if ($null -ne $invState.inventory.backup_slot) {
        $slotInfo = Get-BackupSlotInfo $ctx ([string]$invState.inventory.backup_slot)
        $report.backup_available = [bool]$slotInfo.present -and $null -ne $slotInfo.inventory
      }
    } elseif (-not $invState.present) {
      $report.disabled = $null
      $report.backup_available = $false
    }
    switch ($Action) {
      'Install' { Invoke-InstallAction $ctx $report $invState $states }
      'Uninstall' { Invoke-UninstallAction $ctx $report $invState $states }
      'Rollback' { Invoke-RollbackAction $ctx $report $invState $states }
      'Disable' { Invoke-DisableAction $ctx $report $invState $states }
      'Enable' { Invoke-EnableAction $ctx $report $invState $states }
    }
    return $report
  } catch {
    $message = $_.Exception.Message
    if ($null -eq $report) { $report = New-Report $null $Action }
    $conflictCode = if ($message -match '^([a-z_]+):') { $Matches[1] } else { 'error' }
    $code = if ($message -match '^(unsafe_path|path_outside_scope|reparse_point_refused|inventory_invalid|foreign_|duplicate_|modified_files|backup_corrupt|apply_conflict|entry_)') { 3 } else { 1 }
    if ($null -ne $ctx) {
      $report.scope = [string]$ctx.Scope
      $report.profile = [string]$ctx.BaseRoot
      $report.profile_source = [string]$ctx.ProfileSource
      $report.target = [string]$ctx.InstallDir
      $report.source = [string]$ctx.SourceRoot
      $report.version = [string]$ctx.Payload.sha256
      $report.payload_sha256 = [string]$ctx.Payload.sha256
      $report.payload = @($ctx.Payload.files)
      $report.duplicate_check = $ctx.Duplicate
    }
    $report.conflicts = @([ordered]@{ code = $conflictCode; detail = $message })
    $report.status = if ($code -eq 3) { 'conflict' } else { 'error' }
    $report.exit_code = $code
    if ($code -eq 1) { [Console]::Error.WriteLine("aw-swe OMP install error: $message") }
    return $report
  }
}

$result = Invoke-Main
Write-Report $result
exit ([int]$result.exit_code)
