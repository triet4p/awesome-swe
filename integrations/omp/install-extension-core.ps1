#requires -Version 7.0
<#
Internal engine for install-extension.ps1. Dot-sourced into the installer's
scope; not a user-facing entry point.

Shared path containment, payload discovery, ownership inventory, staging,
journaled transactions, recovery, and uninstall primitives. Every target path
is canonicalized, containment checked against its scope root, and refused when
it or any existing component below the scope root is a reparse point
(symlink/junction). Deletion only targets exact inventory-listed paths whose
bytes still match the inventory; nothing is deleted by prefix or wildcard.
#>

$script:ExtensionId = 'aw-swe'
$script:InventoryFileName = 'aw-swe-inventory.json'
$script:StateDirName = '.aw-swe-state'
$script:InventorySchema = 'aw-swe-omp-install-inventory/1'
$script:JournalSchema = 'aw-swe-omp-install-journal/1'
$script:ReportSchema = 'aw-swe-omp-install-report/1'
$script:ReservedNames = @($script:InventoryFileName, $script:StateDirName, ($script:InventoryFileName + '.tmp'))

function Get-TextSha256([string]$Text) {
  return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($Text))).ToLowerInvariant()
}

function Test-IsReparsePoint([string]$Path) {
  try { $attributes = [IO.File]::GetAttributes($Path) } catch { return $false }
  return (($attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0)
}

function Test-IsDirectory([string]$Path) {
  try { $attributes = [IO.File]::GetAttributes($Path) } catch { return $false }
  return (($attributes -band [IO.FileAttributes]::Directory) -ne 0)
}

function Test-RegularFile([string]$Path) {
  if (-not [IO.File]::Exists($Path)) { return $false }
  return -not (Test-IsReparsePoint $Path)
}

function Get-FileSha256([string]$Path) {
  if (Test-IsReparsePoint $Path) { throw "reparse_point_refused: $Path" }
  if (-not [IO.File]::Exists($Path)) { throw "missing_file: $Path" }
  return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Assert-NotReparsePoint([string]$Path) {
  if (Test-IsReparsePoint $Path) { throw "reparse_point_refused: $Path" }
}

function Assert-SafeRelativePath([string]$Relative) {
  if ([string]::IsNullOrWhiteSpace($Relative)) { throw 'unsafe_path: empty path' }
  $normalized = $Relative.Replace('\', '/')
  if ($normalized.Contains(':') -or $normalized.StartsWith('/') -or
      $normalized.IndexOfAny([char[]]'*?<>|') -ge 0 -or $normalized -match '[\x00-\x1f]') {
    throw "unsafe_path: $Relative"
  }
  $parts = @($normalized.Split('/'))
  foreach ($part in $parts) {
    if ($part -eq '' -or $part -eq '.' -or $part -eq '..' -or
        $part.EndsWith('.') -or $part.EndsWith(' ')) {
      throw "unsafe_path: $Relative"
    }
  }
  return ($parts -join '/')
}

function Resolve-ScopedPath([string]$ScopeRoot, [string]$Relative) {
  $fullRoot = [IO.Path]::GetFullPath($ScopeRoot)
  Assert-NotReparsePoint $fullRoot
  $rootTrim = $fullRoot.TrimEnd('\', '/')
  if ($rootTrim.EndsWith(':')) { $rootTrim += '\' }
  $prefix = if ($rootTrim.EndsWith('\')) { $rootTrim } else { $rootTrim + '\' }
  $normalized = Assert-SafeRelativePath $Relative
  $current = $rootTrim
  foreach ($segment in $normalized.Split('/')) {
    $current = Join-Path $current $segment
    Assert-NotReparsePoint $current
  }
  $full = [IO.Path]::GetFullPath($current)
  if (-not $full.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw "path_outside_scope: $Relative"
  }
  return $full
}

function Ensure-Directory([string]$Path) {
  if (-not (Test-IsDirectory $Path)) { $null = [IO.Directory]::CreateDirectory($Path) }
}

function Move-FileWithRetry([string]$Source, [string]$Destination, [bool]$Overwrite) {
  for ($attempt = 0; ; $attempt++) {
    try {
      [IO.File]::Move($Source, $Destination, $Overwrite)
      return
    } catch {
      if ($attempt -ge 4) { throw }
      Start-Sleep -Milliseconds 50
    }
  }
}

function Remove-EmptyDirectory([string]$Path) {
  if (-not (Test-IsDirectory $Path)) { return }
  if (Test-IsReparsePoint $Path) { return }
  try {
    if (-not [IO.Directory]::EnumerateFileSystemEntries($Path).GetEnumerator().MoveNext()) {
      [IO.Directory]::Delete($Path, $false)
    }
  } catch { }
}

function Write-JsonAtomic($Ctx, [string]$Relative, $Object) {
  $target = Resolve-ScopedPath $Ctx.InstallDir $Relative
  $temp = Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/write.tmp')
  Ensure-Directory (Split-Path -Parent $target)
  Ensure-Directory (Split-Path -Parent $temp)
  if (Test-IsReparsePoint $temp) { throw "reparse_point_refused: $temp" }
  $text = ($Object | ConvertTo-Json -Depth 12) + "`n"
  [IO.File]::WriteAllText($temp, $text, [Text.UTF8Encoding]::new($false))
  Move-FileWithRetry $temp $target $true
}

function Get-BackupSlotInfo($Ctx, [string]$Slot) {
  $info = @{ present = $false; inventory = $null; error = $null; dir = $null; filesDir = $null }
  $dir = Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/backup-' + $Slot)
  if (-not (Test-IsDirectory $dir)) { return $info }
  $info.present = $true
  $info.dir = $dir
  $info.filesDir = Join-Path $dir 'files'
  $invPath = Join-Path $dir 'inventory.json'
  if (-not (Test-RegularFile $invPath)) { $info.error = 'backup_corrupt: missing inventory'; return $info }
  try { $inv = Get-Content -LiteralPath $invPath -Raw | ConvertFrom-Json } catch { $info.error = 'backup_corrupt: json'; return $info }
  $bad = Test-InventoryObject $inv $Ctx.InstallDir
  if ($bad) { $info.error = 'backup_corrupt: ' + $bad; return $info }
  $info.inventory = $inv
  return $info
}

function Get-SourcePayload([string]$SourceRoot) {
  $root = [IO.Path]::GetFullPath($SourceRoot)
  if (-not (Test-IsDirectory $root)) { throw "source_missing: $root" }
  $seen = [ordered]@{}
  $queue = [System.Collections.Generic.Queue[string]]::new()
  $queue.Enqueue('index.ts')
  $specRegex = [regex]'from\s+["''](\./[^"'']+)["'']|import\s*\(\s*["''](\./[^"'']+)["'']\s*\)'
  while ($queue.Count -gt 0) {
    $relative = $queue.Dequeue()
    if ($seen.Contains($relative)) { continue }
    $target = Resolve-ScopedPath $root $relative
    if (-not (Test-RegularFile $target)) { throw "source_missing_module: $relative" }
    $text = [IO.File]::ReadAllText($target)
    $seen[$relative] = [ordered]@{
      path = $relative
      sha256 = (Get-FileSha256 $target)
      bytes = [int64](Get-Item -LiteralPath $target).Length
    }
    foreach ($match in $specRegex.Matches($text)) {
      $spec = if ($match.Groups[1].Success) { $match.Groups[1].Value } else { $match.Groups[2].Value }
      $dependency = $spec.Substring(2)
      $chosen = $null
      if ($dependency.EndsWith('.ts') -or $dependency.EndsWith('.js')) {
        $chosen = Assert-SafeRelativePath $dependency
        if (-not (Test-RegularFile (Resolve-ScopedPath $root $chosen))) {
          throw "source_missing_import: $dependency (from $relative)"
        }
      } else {
        foreach ($suffix in @('.ts', '.js')) {
          $candidate = Assert-SafeRelativePath ($dependency + $suffix)
          if (Test-RegularFile (Resolve-ScopedPath $root $candidate)) { $chosen = $candidate; break }
        }
        if (-not $chosen) { throw "source_missing_import: $dependency (from $relative)" }
      }
      if (-not $seen.Contains($chosen)) { $queue.Enqueue($chosen) }
    }
  }
  $files = @($seen.Values | Sort-Object { $_.path })
  $manifest = ''
  foreach ($file in $files) { $manifest += "$($file.path)`n$($file.sha256)`n" }
  return @{ files = $files; sha256 = (Get-TextSha256 $manifest); source = $root }
}

function Test-InventoryObject($Inventory, [string]$ExpectedDestination) {
  if ($null -eq $Inventory) { return 'empty' }
  $names = @($Inventory.PSObject.Properties.Name)
  foreach ($required in @('schema', 'extension_id', 'scope', 'destination', 'version', 'payload_sha256', 'installed_at', 'updated_at', 'disabled', 'backup_slot', 'files')) {
    if ($names -notcontains $required) { return "missing field $required" }
  }
  if ([string]$Inventory.schema -ne $script:InventorySchema) { return 'schema' }
  if ([string]$Inventory.extension_id -ne $script:ExtensionId) { return 'extension_id' }
  if (@('user', 'project') -notcontains [string]$Inventory.scope) { return 'scope' }
  $destination = [IO.Path]::GetFullPath([string]$Inventory.destination).TrimEnd('\', '/')
  $expected = [IO.Path]::GetFullPath($ExpectedDestination).TrimEnd('\', '/')
  if (-not $destination.Equals($expected, [StringComparison]::OrdinalIgnoreCase)) { return 'destination' }
  if ($Inventory.disabled -isnot [bool]) { return 'disabled' }
  if ($null -ne $Inventory.backup_slot -and @('a', 'b') -notcontains [string]$Inventory.backup_slot) { return 'backup_slot' }
  if ([string]$Inventory.version -notmatch '^[0-9a-f]{64}$') { return 'version' }
  if ([string]$Inventory.payload_sha256 -notmatch '^[0-9a-f]{64}$') { return 'payload_sha256' }
  if ($null -eq $Inventory.files) { return 'files' }
  $seen = @{}
  $manifest = ''
  foreach ($file in @($Inventory.files)) {
    try { $path = Assert-SafeRelativePath ([string]$file.path) } catch { return 'file path' }
    if ($path -ne [string]$file.path) { return 'file path' }
    $reserved = @($script:ReservedNames | Where-Object { $_.Equals($path, [StringComparison]::OrdinalIgnoreCase) }).Count -gt 0
    if ($reserved -or $path.StartsWith($script:StateDirName + '/', [StringComparison]::OrdinalIgnoreCase)) { return 'reserved file path' }
    if ($seen.ContainsKey($path)) { return 'duplicate file path' }
    if ([string]$file.sha256 -notmatch '^[0-9a-f]{64}$') { return 'file sha256' }
    if ($null -eq $file.bytes -or [int64]$file.bytes -lt 0) { return 'file bytes' }
    $seen[$path] = $true
    $manifest += "$path`n$([string]$file.sha256)`n"
  }
  $digest = Get-TextSha256 $manifest
  if ([string]$Inventory.payload_sha256 -ne $digest -or [string]$Inventory.version -ne $digest) { return 'payload digest' }
  return $null
}

function Get-InventoryState($Ctx) {
  $result = @{ present = $false; inventory = $null; error = $null }
  if (-not (Test-IsDirectory $Ctx.InstallDir)) { return $result }
  if (Test-IsReparsePoint $Ctx.InstallDir) { $result.error = 'reparse point destination'; return $result }
  $invPath = Join-Path $Ctx.InstallDir $script:InventoryFileName
  if (Test-IsReparsePoint $invPath) { $result.error = 'reparse point inventory'; return $result }
  if (Test-IsDirectory $invPath) { $result.error = 'inventory is a directory'; return $result }
  if (-not [IO.File]::Exists($invPath)) { return $result }
  try { $inventory = Get-Content -LiteralPath $invPath -Raw | ConvertFrom-Json } catch { $result.error = 'json'; return $result }
  $bad = Test-InventoryObject $inventory $Ctx.InstallDir
  if ($bad) { $result.error = $bad; $result.inventory = $inventory; return $result }
  $result.present = $true
  $result.inventory = $inventory
  return $result
}

function Get-PlacementPath($Ctx, [string]$Relative, [bool]$Disabled) {
  if ($Disabled -and $Relative -eq 'index.ts') {
    return Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/disabled-index.ts')
  }
  return Resolve-ScopedPath $Ctx.InstallDir $Relative
}

function Get-OwnedStates($Ctx, $Inventory) {
  $states = @()
  if ($null -eq $Inventory) { return $states }
  $disabled = [bool]$Inventory.disabled
  foreach ($file in @($Inventory.files)) {
    $path = [string]$file.path
    $entry = [ordered]@{ path = $path; sha256 = [string]$file.sha256; bytes = [int64]$file.bytes; state = 'missing'; actual_sha256 = $null; root_state = $null; disabled_state = $null }
    try {
      $target = Get-PlacementPath $Ctx $path $disabled
      $rootTarget = Resolve-ScopedPath $Ctx.InstallDir $path
    } catch { $entry.state = 'unsafe'; $states += $entry; continue }
    if ($path -eq 'index.ts') {
      try { $disabledTarget = Get-PlacementPath $Ctx 'index.ts' $true } catch { $entry.state = 'unsafe'; $states += $entry; continue }
      if ((Test-IsReparsePoint $rootTarget) -or (Test-IsDirectory $rootTarget)) { $entry.root_state = 'unsafe' }
      elseif ([IO.File]::Exists($rootTarget)) {
        $rootHash = Get-FileSha256 $rootTarget
        $entry.root_state = if ($rootHash -eq $entry.sha256) { 'present' } else { 'modified' }
      } else { $entry.root_state = 'missing' }
      if ((Test-IsReparsePoint $disabledTarget) -or (Test-IsDirectory $disabledTarget)) { $entry.disabled_state = 'unsafe' }
      elseif ([IO.File]::Exists($disabledTarget)) {
        $disabledHash = Get-FileSha256 $disabledTarget
        $entry.disabled_state = if ($disabledHash -eq $entry.sha256) { 'present' } else { 'modified' }
      } else { $entry.disabled_state = 'missing' }
      $primary = if ($disabled) { $entry.disabled_state } else { $entry.root_state }
      $secondary = if ($disabled) { $entry.root_state } else { $entry.disabled_state }
      if ($entry.root_state -eq 'unsafe' -or $entry.disabled_state -eq 'unsafe') { $entry.state = 'unsafe' }
      elseif ($primary -eq 'missing' -and $secondary -eq 'missing') { $entry.state = 'missing' }
      elseif ($primary -ne 'missing' -and $secondary -ne 'missing') { $entry.state = 'both_present' }
      elseif ($primary -eq 'missing') { $entry.state = if ($secondary -eq 'present') { 'misplaced' } else { 'modified' } }
      else { $entry.state = $primary }
      $states += $entry
      continue
    }
    if ((Test-IsReparsePoint $target) -or (Test-IsDirectory $target)) { $entry.state = 'unsafe'; $states += $entry; continue }
    if ([IO.File]::Exists($target)) {
      $actual = Get-FileSha256 $target
      $entry.actual_sha256 = $actual
      $entry.state = if ($actual -eq $entry.sha256) { 'present' } else { 'modified' }
    }
    $states += $entry
  }
  return $states
}

function Get-UnownedStateEntries($Ctx) {
  $entries = @()
  if (-not (Test-IsDirectory $Ctx.StateDir) -or (Test-IsReparsePoint $Ctx.StateDir)) { return $entries }
  $stateFull = [IO.Path]::GetFullPath($Ctx.StateDir).TrimEnd('\', '/')
  $stack = [System.Collections.Generic.Stack[string]]::new()
  $stack.Push($stateFull)
  while ($stack.Count -gt 0) {
    $dir = $stack.Pop()
    try { $items = @([IO.Directory]::EnumerateFileSystemEntries($dir)) } catch { continue }
    foreach ($item in $items) {
      $rel = $item.Substring($stateFull.Length).TrimStart('\', '/').Replace('\', '/')
      $label = $script:StateDirName + '/' + $rel
      if (Test-IsReparsePoint $item) { $entries += $label; continue }
      if (Test-IsDirectory $item) { $stack.Push($item); continue }
      $entries += $label
    }
  }
  return @($entries | Sort-Object)
}

function New-InventoryObject($Ctx, $Files, [bool]$Disabled, $BackupSlot, $BeforeInventory) {
  $now = [DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ')
  $installedAt = if ($null -ne $BeforeInventory -and $BeforeInventory.installed_at) { [string]$BeforeInventory.installed_at } else { $now }
  $fileList = @()
  $manifest = ''
  foreach ($file in @($Files)) {
    $fileList += [ordered]@{ path = [string]$file.path; sha256 = [string]$file.sha256; bytes = [int64]$file.bytes }
    $manifest += "$($file.path)`n$($file.sha256)`n"
  }
  $digest = Get-TextSha256 $manifest
  return [ordered]@{
    schema = $script:InventorySchema
    extension_id = $script:ExtensionId
    scope = [string]$Ctx.Scope
    destination = [string]$Ctx.InstallDir
    version = $digest
    payload_sha256 = $digest
    installed_at = $installedAt
    updated_at = $now
    disabled = $Disabled
    backup_slot = $BackupSlot
    files = $fileList
  }
}

function Copy-InventoryShape($Inventory, [bool]$Disabled, $BackupSlot, [string]$UpdatedAt) {
  $fileList = @()
  foreach ($file in @($Inventory.files)) {
    $fileList += [ordered]@{ path = [string]$file.path; sha256 = [string]$file.sha256; bytes = [int64]$file.bytes }
  }
  return [ordered]@{
    schema = $script:InventorySchema
    extension_id = $script:ExtensionId
    scope = [string]$Inventory.scope
    destination = [string]$Inventory.destination
    version = [string]$Inventory.version
    payload_sha256 = [string]$Inventory.payload_sha256
    installed_at = [string]$Inventory.installed_at
    updated_at = $UpdatedAt
    disabled = $Disabled
    backup_slot = $BackupSlot
    files = $fileList
  }
}

function Copy-BeforeSnapshot($Ctx, $Inventory) {
  $txFilesDir = Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/tx-backup/files')
  Ensure-Directory $txFilesDir
  foreach ($file in @($Inventory.files)) {
    $path = [string]$file.path
    $source = Get-PlacementPath $Ctx $path ([bool]$Inventory.disabled)
    if (-not (Test-RegularFile $source) -or (Get-FileSha256 $source) -ne [string]$file.sha256) {
      throw "modified_files: $path"
    }
    $destination = Resolve-ScopedPath $txFilesDir $path
    Ensure-Directory (Split-Path -Parent $destination)
    [IO.File]::Copy($source, $destination, $true)
    if ((Get-FileSha256 $destination) -ne [string]$file.sha256) { throw "snapshot_verify_failed: $path" }
  }
}

function Stage-Files($Ctx, $Files, [string]$FilesRoot) {
  $stagingFilesDir = Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/staging/files')
  Ensure-Directory $stagingFilesDir
  $map = @{}
  foreach ($file in @($Files)) {
    $path = [string]$file.path
    $source = Resolve-ScopedPath $FilesRoot $path
    if (-not (Test-RegularFile $source)) { throw "source_missing_module: $path" }
    $destination = Resolve-ScopedPath $stagingFilesDir $path
    Ensure-Directory (Split-Path -Parent $destination)
    [IO.File]::Copy($source, $destination, $true)
    if ((Get-FileSha256 $destination) -ne [string]$file.sha256) { throw "source_changed: $path" }
    $map[$path] = $destination
  }
  return $map
}

function Clear-ScratchDir($Ctx, [string]$DirName, [string[]]$CandidatePaths) {
  try { $dir = Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/' + $DirName) } catch { return }
  if (-not (Test-IsDirectory $dir)) { return }
  $filesDir = Join-Path $dir 'files'
  foreach ($path in @($CandidatePaths | Sort-Object -Unique)) {
    try { $target = Resolve-ScopedPath $filesDir $path } catch { continue }
    if (Test-RegularFile $target) { [IO.File]::Delete($target) }
  }
  Remove-EmptyDirectory $filesDir
  Remove-EmptyDirectory $dir
}

function Clear-BackupSlot($Ctx, [string]$Slot, [hashtable]$CandidatePaths, [hashtable]$ExpectedHashes) {
  $notes = @()
  try { $slotDir = Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/backup-' + $Slot) } catch { return $notes }
  if (-not (Test-IsDirectory $slotDir) -or (Test-IsReparsePoint $slotDir)) { return $notes }
  $filesDir = Join-Path $slotDir 'files'
  foreach ($path in @($CandidatePaths.Keys | Sort-Object)) {
    try { $target = Resolve-ScopedPath $filesDir $path } catch { $notes += "preserved_unsafe:$path"; continue }
    if (Test-IsReparsePoint $target) { $notes += "preserved_unsafe:$path"; continue }
    if (Test-RegularFile $target) {
      if ($ExpectedHashes -and $ExpectedHashes.ContainsKey($path) -and (Get-FileSha256 $target) -ne [string]$ExpectedHashes[$path]) {
        $notes += "preserved_modified_backup:$path"
        continue
      }
      [IO.File]::Delete($target)
    }
  }
  $invFile = Join-Path $slotDir 'inventory.json'
  if (Test-RegularFile $invFile) { [IO.File]::Delete($invFile) }
  Remove-EmptyDirectory $filesDir
  Remove-EmptyDirectory $slotDir
  return $notes
}

function Remove-KnownTempFiles($Ctx) {
  if (-not (Test-IsDirectory $Ctx.StateDir)) { return }
  foreach ($name in @('write.tmp', 'restore.tmp')) {
    $path = Join-Path $Ctx.StateDir $name
    if (Test-RegularFile $path) { try { [IO.File]::Delete($path) } catch { } }
  }
}

function Invoke-OrphanCleanup($Ctx) {
  $invState = Get-InventoryState $Ctx
  $known = @{}
  foreach ($file in $Ctx.Payload.files) { $known[[string]$file.path] = $true }
  $activeSlot = $null
  if ($invState.present) {
    foreach ($file in @($invState.inventory.files)) { $known[[string]$file.path] = $true }
    if ($null -ne $invState.inventory.backup_slot) { $activeSlot = [string]$invState.inventory.backup_slot }
  }
  $known[$script:InventoryFileName] = $true
  Clear-ScratchDir $Ctx 'staging' @($known.Keys)
  Clear-ScratchDir $Ctx 'tx-backup' @($known.Keys)
  foreach ($slot in @('a', 'b')) {
    if ($slot -eq $activeSlot) { continue }
    $slotInfo = Get-BackupSlotInfo $Ctx $slot
    $candidates = @{}
    foreach ($key in $known.Keys) { $candidates[$key] = $true }
    $expected = @{}
    if ($null -ne $slotInfo.inventory) {
      foreach ($file in @($slotInfo.inventory.files)) {
        $candidates[[string]$file.path] = $true
        $expected[[string]$file.path] = [string]$file.sha256
      }
    }
    $null = Clear-BackupSlot $Ctx $slot $candidates $expected
  }
  Remove-KnownTempFiles $Ctx
}

function Invoke-ApplyPlacements($Ctx, $BeforeInventory, $AfterInventory, [hashtable]$Staged, [string]$InterruptPoint) {
  $beforeMap = @{}; $afterMap = @{}
  if ($null -ne $BeforeInventory) { foreach ($file in @($BeforeInventory.files)) { $beforeMap[[string]$file.path] = $file } }
  foreach ($file in @($AfterInventory.files)) { $afterMap[[string]$file.path] = $file }
  $beforeDisabled = ($null -ne $BeforeInventory) -and [bool]$BeforeInventory.disabled
  $afterDisabled = [bool]$AfterInventory.disabled
  $moved = 0
  foreach ($path in @($beforeMap.Keys + $afterMap.Keys | Sort-Object -Unique)) {
    $before = $beforeMap[$path]
    $after = $afterMap[$path]
    $beforeLocation = if ($null -ne $before) { Get-PlacementPath $Ctx $path $beforeDisabled } else { $null }
    $afterLocation = if ($null -ne $after) { Get-PlacementPath $Ctx $path $afterDisabled } else { $null }
    if ($null -ne $after) {
      if (-not $Staged.ContainsKey($path)) { throw "staging_missing: $path" }
      $stagedPath = $Staged[$path]
      if (Test-IsReparsePoint $afterLocation) { throw "reparse_point_refused: $afterLocation" }
      if ([IO.File]::Exists($afterLocation) -or (Test-IsDirectory $afterLocation)) {
        if (-not ($null -ne $before -and $beforeLocation -eq $afterLocation -and
              (Test-RegularFile $afterLocation) -and (Get-FileSha256 $afterLocation) -eq [string]$before.sha256)) {
          throw "apply_conflict: $path"
        }
      }
      if ($null -ne $before -and $beforeLocation -ne $afterLocation -and (Test-RegularFile $beforeLocation)) {
        if ((Get-FileSha256 $beforeLocation) -ne [string]$before.sha256) { throw "apply_conflict: $path" }
        [IO.File]::Delete($beforeLocation)
      }
      Ensure-Directory (Split-Path -Parent $afterLocation)
      try { Move-FileWithRetry $stagedPath $afterLocation $true } catch {
        throw "apply_move_failed: $path ($($_.Exception.Message))"
      }
      $moved++
      if (($InterruptPoint -eq 'mid-apply' -or $InterruptPoint -eq 'mid-rollback') -and $moved -ge 1) {
        [Environment]::Exit(70)
      }
    } elseif ($null -ne $before -and (Test-RegularFile $beforeLocation)) {
      if ((Get-FileSha256 $beforeLocation) -ne [string]$before.sha256) { throw "apply_conflict: $path" }
      [IO.File]::Delete($beforeLocation)
    }
  }
  return $moved
}

function Remove-InstalledFiles($Ctx, $Inventory, [string]$Interrupt) {
  $removed = @(); $preservedModified = @(); $preservedUnsafe = @(); $notes = @()
  $deleted = $false
  $rootPath = Resolve-ScopedPath $Ctx.InstallDir 'index.ts'
  $disabledPath = Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/disabled-index.ts')
  foreach ($state in (Get-OwnedStates $Ctx $Inventory)) {
    $path = [string]$state.path
    if ($state.state -eq 'unsafe') { $preservedUnsafe += $path; continue }
    if ($state.state -eq 'missing') { continue }
    if ($state.state -eq 'modified') { $preservedModified += $path; continue }
    if ($path -eq 'index.ts' -and ($state.state -eq 'both_present' -or $state.state -eq 'misplaced')) {
      foreach ($loc in @(@{ p = $rootPath; label = 'root' }, @{ p = $disabledPath; label = 'disabled' })) {
        if (-not (Test-RegularFile $loc.p)) { continue }
        if ((Get-FileSha256 $loc.p) -eq [string]$state.sha256) {
          [IO.File]::Delete($loc.p)
          if ($loc.label -eq 'root') { $notes += 'removed_root_entry_copy:index.ts' } else { $notes += 'removed_disabled_entry_copy:index.ts' }
          if ($removed -notcontains 'index.ts') { $removed += 'index.ts' }
          $deleted = $true
          if ($Interrupt -eq 'mid-uninstall' -and $deleted) { [Environment]::Exit(70) }
        } else {
          $label = if ($loc.label -eq 'root') { 'index.ts' } else { $script:StateDirName + '/disabled-index.ts' }
          if ($preservedModified -notcontains $label) { $preservedModified += $label }
          if ($loc.label -eq 'root' -and $notes -notcontains 'loader_entry_remains:index.ts') { $notes += 'loader_entry_remains:index.ts' }
        }
      }
      continue
    }
    if ($state.state -ne 'present') { continue }
    $target = $null
    try { $target = Get-PlacementPath $Ctx $path ([bool]$Inventory.disabled) } catch { $preservedUnsafe += $path; continue }
    if (Test-IsReparsePoint $target) { $preservedUnsafe += $path; continue }
    if (-not (Test-RegularFile $target)) { continue }
    if ((Get-FileSha256 $target) -ne [string]$state.sha256) { $preservedModified += $path; continue }
    [IO.File]::Delete($target)
    $removed += $path
    $deleted = $true
    if ($Interrupt -eq 'mid-uninstall' -and $deleted) { [Environment]::Exit(70) }
  }
  return @{ removed = $removed; preserved_modified = $preservedModified; preserved_unsafe = $preservedUnsafe; notes = $notes }
}

function Clear-AllBackupSlots($Ctx, [string[]]$KnownPaths) {
  $notes = @()
  foreach ($slot in @('a', 'b')) {
    $slotInfo = Get-BackupSlotInfo $Ctx $slot
    $candidates = @{}
    foreach ($path in $KnownPaths) { $candidates[$path] = $true }
    $candidates[$script:InventoryFileName] = $true
    $expected = @{}
    if ($null -ne $slotInfo.inventory) {
      foreach ($file in @($slotInfo.inventory.files)) {
        $candidates[[string]$file.path] = $true
        $expected[[string]$file.path] = [string]$file.sha256
      }
    }
    $notes += @(Clear-BackupSlot $Ctx $slot $candidates $expected)
  }
  return $notes
}

function Complete-Uninstall($Ctx, $Inventory, [string]$Interrupt = '') {
  $unowned = Get-UnownedEntries $Ctx $Inventory
  $removedInfo = Remove-InstalledFiles $Ctx $Inventory $Interrupt
  $known = @{}
  foreach ($file in @($Inventory.files)) { $known[[string]$file.path] = $true }
  foreach ($file in $Ctx.Payload.files) { $known[[string]$file.path] = $true }
  $notes = @()
  $notes += @(Clear-AllBackupSlots $Ctx @($known.Keys))
  Clear-ScratchDir $Ctx 'staging' @($known.Keys)
  Clear-ScratchDir $Ctx 'tx-backup' @($known.Keys)
  if (Test-IsDirectory $Ctx.StateDir) {
    foreach ($name in @('write.tmp', 'restore.tmp', 'inventory.tmp')) {
      $temp = Join-Path $Ctx.StateDir $name
      if (Test-RegularFile $temp) { [IO.File]::Delete($temp) }
    }
  }
  $invPath = Join-Path $Ctx.InstallDir $script:InventoryFileName
  if (Test-RegularFile $invPath) { [IO.File]::Delete($invPath) }
  $journalPath = Join-Path $Ctx.StateDir 'journal.json'
  if (Test-RegularFile $journalPath) { [IO.File]::Delete($journalPath) }
  foreach ($sub in @('staging/files', 'staging', 'tx-backup/files', 'tx-backup', 'backup-a/files', 'backup-a', 'backup-b/files', 'backup-b')) {
    $dir = Join-Path $Ctx.StateDir $sub.Replace('/', [IO.Path]::DirectorySeparatorChar)
    Remove-EmptyDirectory $dir
  }
  Remove-EmptyDirectory $Ctx.StateDir
  Remove-EmptyDirectory $Ctx.InstallDir
  $stateLeftovers = @(Get-UnownedStateEntries $Ctx | Where-Object { $removedInfo.preserved_modified -notcontains $_ -and $removedInfo.preserved_unsafe -notcontains $_ })
  return @{
    removed = $removedInfo.removed
    preserved_modified = $removedInfo.preserved_modified
    preserved_unsafe = $removedInfo.preserved_unsafe
    preserved_unowned = @(@($unowned) + @($stateLeftovers) | Sort-Object -Unique)
    notes = @(@($notes) + @($removedInfo.notes))
    remaining = @(Get-UnownedEntries $Ctx $Inventory)
  }
}

function Restore-EntryPlacement($Ctx, $Journal) {
  $before = $Journal.before_inventory
  $after = $Journal.after_inventory
  $beforeMap = @{}; $afterMap = @{}
  foreach ($file in @($before.files)) { $beforeMap[[string]$file.path] = $file }
  foreach ($file in @($after.files)) { $afterMap[[string]$file.path] = $file }
  $beforeDisabled = [bool]$before.disabled
  $expected = if ($beforeMap.ContainsKey('index.ts')) { [string]$beforeMap['index.ts'].sha256 } elseif ($afterMap.ContainsKey('index.ts')) { [string]$afterMap['index.ts'].sha256 } else { $null }
  $root = Resolve-ScopedPath $Ctx.InstallDir 'index.ts'
  $disabled = Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/disabled-index.ts')
  $conflicts = @()
  if ($beforeDisabled) {
    if (-not (Test-RegularFile $disabled)) {
      if (Test-RegularFile $root -and (Get-FileSha256 $root) -eq $expected) {
        Ensure-Directory $Ctx.StateDir
        Move-FileWithRetry $root $disabled $false
      } else { $conflicts += 'recovery_entry_missing:index.ts' }
    } elseif (Test-RegularFile $root) {
      $conflicts += 'recovery_conflict:index.ts'
    }
  } else {
    if (-not (Test-RegularFile $root)) {
      if (Test-RegularFile $disabled -and (Get-FileSha256 $disabled) -eq $expected) {
        Move-FileWithRetry $disabled $root $false
      } else { $conflicts += 'recovery_entry_missing:index.ts' }
    } elseif (Test-RegularFile $disabled) {
      $conflicts += 'recovery_conflict:index.ts'
    }
  }
  Write-JsonAtomic $Ctx $script:InventoryFileName $before
  return @{ notes = @(); conflicts = $conflicts }
}

function Restore-BeforeState($Ctx, $Journal) {
  $before = $Journal.before_inventory
  $after = $Journal.after_inventory
  $beforeMap = @{}; $afterMap = @{}
  if ($null -ne $before) { foreach ($file in @($before.files)) { $beforeMap[[string]$file.path] = $file } }
  if ($null -ne $after) { foreach ($file in @($after.files)) { $afterMap[[string]$file.path] = $file } }
  $beforeDisabled = ($null -ne $before) -and [bool]$before.disabled
  $conflicts = @()
  $txFilesDir = Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/tx-backup/files')
  foreach ($path in @($beforeMap.Keys + $afterMap.Keys | Sort-Object -Unique)) {
    if ($path -eq 'index.ts') { continue }
    $b = $beforeMap[$path]
    $a = $afterMap[$path]
    try { $target = Resolve-ScopedPath $Ctx.InstallDir $path } catch { $conflicts += "recovery_unsafe:$path"; continue }
    if ($null -ne $b) {
      $ok = $false
      if (Test-RegularFile $target) {
        $hash = Get-FileSha256 $target
        if ($hash -eq [string]$b.sha256) { $ok = $true }
        elseif ($null -eq $a -or $hash -ne [string]$a.sha256) { $conflicts += "recovery_conflict:$path"; continue }
      }
      if (-not $ok) {
        $backup = Resolve-ScopedPath $txFilesDir $path
        if ((Test-RegularFile $backup) -and (Get-FileSha256 $backup) -eq [string]$b.sha256) {
          $temp = Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/restore.tmp')
          Ensure-Directory (Split-Path -Parent $temp)
          [IO.File]::Copy($backup, $temp, $true)
          Ensure-Directory (Split-Path -Parent $target)
          Move-FileWithRetry $temp $target $true
        } else { $conflicts += "recovery_backup_missing:$path" }
      }
    } elseif (Test-RegularFile $target) {
      $hash = Get-FileSha256 $target
      if ($null -ne $a -and $hash -eq [string]$a.sha256) { [IO.File]::Delete($target) }
      else { $conflicts += "recovery_conflict:$path" }
    }
  }
  $root = Resolve-ScopedPath $Ctx.InstallDir 'index.ts'
  $disabled = Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/disabled-index.ts')
  $backupEntry = Resolve-ScopedPath $txFilesDir 'index.ts'
  $bEntry = $beforeMap['index.ts']
  $aEntry = $afterMap['index.ts']
  $beforeRootFlag = $null
  $beforeDisabledFlag = $null
  if ($Journal.PSObject.Properties.Name -contains 'before_root_entry_present') { $beforeRootFlag = [bool]$Journal.before_root_entry_present }
  if ($Journal.PSObject.Properties.Name -contains 'before_disabled_entry_present') { $beforeDisabledFlag = [bool]$Journal.before_disabled_entry_present }
  if ($null -ne $bEntry) {
    $restoreFromBackup = {
      param([string]$Destination)
      if ((Test-RegularFile $backupEntry) -and (Get-FileSha256 $backupEntry) -eq [string]$bEntry.sha256) {
        $temp = Resolve-ScopedPath $Ctx.InstallDir ($script:StateDirName + '/restore.tmp')
        Ensure-Directory (Split-Path -Parent $temp)
        [IO.File]::Copy($backupEntry, $temp, $true)
        Ensure-Directory (Split-Path -Parent $Destination)
        Move-FileWithRetry $temp $Destination $true
        return $true
      }
      return $false
    }
    if ($beforeDisabled) {
      $okDisabled = (Test-RegularFile $disabled) -and ((Get-FileSha256 $disabled) -eq [string]$bEntry.sha256)
      if (-not $okDisabled -and -not (& $restoreFromBackup $disabled)) { $conflicts += 'recovery_backup_missing:index.ts' }
      if (Test-RegularFile $root) {
        $hash = Get-FileSha256 $root
        $createdByTx = ($beforeRootFlag -eq $false) -and ($null -ne $aEntry) -and (-not [bool]$after.disabled) -and ($hash -eq [string]$aEntry.sha256)
        if ($createdByTx) { [IO.File]::Delete($root) } else { $conflicts += 'recovery_conflict:index.ts' }
      }
    } else {
      $okRoot = (Test-RegularFile $root) -and ((Get-FileSha256 $root) -eq [string]$bEntry.sha256)
      if (-not $okRoot -and -not (& $restoreFromBackup $root)) { $conflicts += 'recovery_backup_missing:index.ts' }
      if (Test-RegularFile $disabled) {
        $hash = Get-FileSha256 $disabled
        $createdByTx = ($beforeDisabledFlag -eq $false) -and ($null -ne $aEntry) -and ([bool]$after.disabled) -and ($hash -eq [string]$aEntry.sha256)
        if ($createdByTx) { [IO.File]::Delete($disabled) } else { $conflicts += 'recovery_conflict:index.ts' }
      }
    }
  } else {
    foreach ($location in @($root, $disabled)) {
      if (Test-RegularFile $location) {
        $hash = Get-FileSha256 $location
        if ($null -ne $aEntry -and $hash -eq [string]$aEntry.sha256) { [IO.File]::Delete($location) }
        else { $conflicts += 'recovery_conflict:index.ts' }
      }
    }
  }
  $invPath = Join-Path $Ctx.InstallDir $script:InventoryFileName
  if ($null -ne $before) {
    Write-JsonAtomic $Ctx $script:InventoryFileName $before
  } elseif (Test-RegularFile $invPath) {
    [IO.File]::Delete($invPath)
  }
  $beforeSlot = if ($null -ne $before) { $before.backup_slot } else { $null }
  $afterSlot = if ($null -ne $after) { $after.backup_slot } else { $null }
  $known = @{}
  foreach ($path in @($beforeMap.Keys + $afterMap.Keys)) { $known[$path] = $true }
  if ($null -ne $afterSlot -and $afterSlot -ne $beforeSlot) {
    $slotInfo = Get-BackupSlotInfo $Ctx ([string]$afterSlot)
    $candidates = @{}
    foreach ($key in $known.Keys) { $candidates[$key] = $true }
    $candidates[$script:InventoryFileName] = $true
    $expected = @{}
    if ($null -ne $slotInfo.inventory) {
      foreach ($file in @($slotInfo.inventory.files)) { $candidates[[string]$file.path] = $true; $expected[[string]$file.path] = [string]$file.sha256 }
    }
    $null = Clear-BackupSlot $Ctx ([string]$afterSlot) $candidates $expected
  }
  Clear-ScratchDir $Ctx 'staging' @($known.Keys)
  Clear-ScratchDir $Ctx 'tx-backup' @($known.Keys)
  Remove-KnownTempFiles $Ctx
  return @{ notes = @(); conflicts = $conflicts }
}

function Resolve-PendingJournal($Ctx, $Journal) {
  $result = [ordered]@{ operation = [string]$Journal.operation; outcome = 'restored'; notes = @(); conflicts = @() }
  if ([string]$Journal.operation -eq 'uninstall') {
    $completed = Complete-Uninstall $Ctx $Journal.before_inventory
    $result.outcome = 'completed_uninstall'
    $result.notes += @($completed.notes)
  } elseif ([string]$Journal.operation -eq 'disable' -or [string]$Journal.operation -eq 'enable') {
    $restored = Restore-EntryPlacement $Ctx $Journal
    $result.notes += @($restored.notes)
    $result.conflicts += @($restored.conflicts)
  } else {
    $restored = Restore-BeforeState $Ctx $Journal
    $result.notes += @($restored.notes)
    $result.conflicts += @($restored.conflicts)
  }
  $journalPath = Join-Path $Ctx.StateDir 'journal.json'
  if (Test-RegularFile $journalPath) { [IO.File]::Delete($journalPath) }
  Remove-KnownTempFiles $Ctx
  Remove-EmptyDirectory $Ctx.StateDir
  if ([string]$Journal.operation -eq 'uninstall' -or $null -eq $Journal.before_inventory) {
    Remove-EmptyDirectory $Ctx.InstallDir
  }
  return $result
}
