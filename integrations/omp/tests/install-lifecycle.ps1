#requires -Version 7.0
<#
Scratch lifecycle check for integrations/omp/install-extension.ps1.

Every profile, project, and source fixture lives in a unique directory under
.tmp/ and is removed afterwards. The daily OMP profile, real user config, and
Git hooks are never written; a fake user config, a neighbor extension, and a
fake Git repository with a hook sentinel are used only to verify they stay
untouched. No commit or push is performed.
#>
$ErrorActionPreference = 'Stop'

$RepoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
$Installer = Join-Path $RepoRoot 'integrations\omp\install-extension.ps1'
$OmpSource = Join-Path $RepoRoot 'integrations\omp'
$TmpRoot = Join-Path $RepoRoot '.tmp'
if (-not (Test-Path -LiteralPath $TmpRoot)) { New-Item -ItemType Directory -Path $TmpRoot | Out-Null }
$Scratch = Join-Path $TmpRoot ('omp-install-lifecycle-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $Scratch | Out-Null

$script:Checks = 0
function Assert-True([bool]$Condition, [string]$Message) {
  $script:Checks++
  if (-not $Condition) { throw "ASSERT FAILED: $Message" }
  Write-Output ("ok {0} - {1}" -f $script:Checks, $Message)
}
function Assert-Equal($Expected, $Actual, [string]$Message) {
  $script:Checks++
  if ([string]$Expected -ne [string]$Actual) {
    throw "ASSERT FAILED: $Message (expected '$Expected', got '$Actual')"
  }
  Write-Output ("ok {0} - {1}" -f $script:Checks, $Message)
}
function Assert-HasCode($Conflicts, [string]$Code, [string]$Message) {
  $script:Checks++
  $codes = @(@($Conflicts) | ForEach-Object { [string]$_.code })
  if ($codes -notcontains $Code) { throw "ASSERT FAILED: $Message (missing conflict code '$Code'; got '$($codes -join ',')')" }
  Write-Output ("ok {0} - {1}" -f $script:Checks, $Message)
}
function Get-Sha256([string]$Path) {
  return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}
function Get-TreeHash([string]$Root) {
  if (-not (Test-Path -LiteralPath $Root)) { return '<absent>' }
  $rootFull = [IO.Path]::GetFullPath($Root).TrimEnd('\', '/')
  $lines = [System.Collections.Generic.List[string]]::new()
  $stack = [System.Collections.Generic.Stack[string]]::new()
  $stack.Push($rootFull)
  while ($stack.Count -gt 0) {
    $dir = $stack.Pop()
    foreach ($entry in [IO.Directory]::EnumerateFileSystemEntries($dir)) {
      $rel = $entry.Substring($rootFull.Length).TrimStart('\', '/').Replace('\', '/')
      $attributes = [IO.File]::GetAttributes($entry)
      if (($attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { $lines.Add("$rel=<reparse>"); continue }
      if (($attributes -band [IO.FileAttributes]::Directory) -ne 0) { $stack.Push($entry); continue }
      $lines.Add("$rel=$((Get-FileHash -LiteralPath $entry -Algorithm SHA256).Hash.ToLowerInvariant())")
    }
  }
  $sorted = $lines.ToArray()
  [Array]::Sort($sorted, [StringComparer]::Ordinal)
  if ($sorted.Count -eq 0) { return '<empty>' }
  return ($sorted -join "`n")
}
function Get-RepoPayloadHash {
  $lines = @()
  foreach ($file in (Get-ChildItem -LiteralPath $OmpSource -Filter '*.ts' -File | Sort-Object Name)) {
    $lines += ("{0}={1}" -f $file.Name, (Get-Sha256 $file.FullName))
  }
  return ($lines -join "`n")
}
function Invoke-Installer([string[]]$Arguments) {
  $output = & pwsh -NoProfile -File $Installer @Arguments -Json 2>$null
  $exit = $LASTEXITCODE
  $text = ($output | Out-String).Trim()
  try { $report = $text | ConvertFrom-Json } catch { throw "installer returned non-JSON (exit $exit): $text" }
  return @{ exit = $exit; report = $report }
}
function Assert-PayloadMatches([string]$InstallDir, $Payload, [string]$SourceDir, [string]$Label) {
  foreach ($entry in @($Payload)) {
    $installed = Join-Path $InstallDir ([string]$entry.path)
    Assert-True (Test-Path -LiteralPath $installed -PathType Leaf) "$Label installed $($entry.path)"
    Assert-Equal $entry.sha256 (Get-Sha256 $installed) "$Label hash matches payload for $($entry.path)"
    Assert-Equal $entry.sha256 (Get-Sha256 (Join-Path $SourceDir ([string]$entry.path))) "$Label source hash matches for $($entry.path)"
  }
}
function Copy-Source([string]$Destination) {
  New-Item -ItemType Directory -Path $Destination | Out-Null
  Copy-Item -Path (Join-Path $OmpSource '*.ts') -Destination $Destination
}

$Profile = Join-Path $Scratch 'profile'
$Project = Join-Path $Scratch 'project'
$SourceV1 = Join-Path $Scratch 'source-v1'
$SourceV2 = Join-Path $Scratch 'source-v2'
New-Item -ItemType Directory -Path $Profile, (Join-Path $Profile 'extensions'), $Project, (Join-Path $Project '.git\hooks') | Out-Null
Copy-Source $SourceV1
Copy-Source $SourceV2
Add-Content -LiteralPath (Join-Path $SourceV2 'feedback.ts') -Value "`n// v2 marker`n" -NoNewline

Set-Content -LiteralPath (Join-Path $Profile 'config.yml') -Value "modelRoles:`n  default: sentinel`n" -NoNewline
Set-Content -LiteralPath (Join-Path $Profile 'settings.json') -Value '{"theme":"sentinel"}' -NoNewline
Set-Content -LiteralPath (Join-Path $Profile 'extensions\neighbor.ts') -Value '// neighbor extension sentinel' -NoNewline
Set-Content -LiteralPath (Join-Path $Project '.git\hooks\pre-commit') -Value "#!/bin/sh`necho sentinel`n" -NoNewline
Set-Content -LiteralPath (Join-Path $Project '.git\config') -Value "[core]`n`tbare = false`n" -NoNewline

$InstallDir = Join-Path $Profile 'extensions\aw-swe'
$UserArgs = @('-Scope', 'User', '-AgentDir', $Profile, '-ProjectRoot', $Project)
$ProjectArgs = @('-Scope', 'Project', '-ProjectRoot', $Project, '-AgentDir', $Profile)
$ConfigFiles = @(
  (Join-Path $Profile 'config.yml'),
  (Join-Path $Profile 'settings.json'),
  (Join-Path $Profile 'extensions\neighbor.ts'),
  (Join-Path $Project '.git\hooks\pre-commit'),
  (Join-Path $Project '.git\config')
)
$RepoPayloadBefore = Get-RepoPayloadHash
$StableInstallerBefore = Get-Sha256 (Join-Path $RepoRoot 'install.ps1')
$FixedHashesBefore = @{}
foreach ($file in $ConfigFiles) { $FixedHashesBefore[$file] = Get-Sha256 $file }
$HooksBefore = Get-TreeHash (Join-Path $Project '.git\hooks')

try {
  # 1. Preview writes nothing and reports target/profile/version.
  Write-Output '## preview'
  $before = Get-TreeHash $Profile
  $r = Invoke-Installer (@('-Action', 'Preview') + $UserArgs)
  Assert-Equal 0 $r.exit 'preview exits 0'
  Assert-Equal 'preview' $r.report.status 'preview status'
  Assert-Equal $InstallDir ([string]$r.report.target) 'preview shows target'
  Assert-Equal $Profile ([string]$r.report.profile) 'preview shows profile'
  Assert-True ([string]$r.report.version -match '^[0-9a-f]{64}$') 'preview shows content version'
  Assert-True (@($r.report.payload).Count -gt 0) 'preview lists payload modules'
  Assert-True (-not $r.report.writes_performed) 'preview writes_performed false'
  Assert-Equal $false $r.report.installed 'preview installed false'
  Assert-True ($r.report.duplicate_check.checked -and -not $r.report.duplicate_check.present) 'preview checks duplicate destination'
  Assert-Equal $before (Get-TreeHash $Profile) 'preview leaves profile tree unchanged'
  Assert-True (-not (Test-Path -LiteralPath $InstallDir)) 'preview creates no install directory'

  # 2. Write actions require explicit consent.
  Write-Output '## consent gate'
  $r = Invoke-Installer (@('-Action', 'Install', '-SourceDir', $SourceV1) + $UserArgs)
  Assert-Equal 2 $r.exit 'install without consent exits 2'
  Assert-Equal 'consent_required' $r.report.status 'install without consent reports consent_required'
  Assert-True (-not $r.report.writes_performed) 'install without consent writes nothing'
  Assert-Equal $before (Get-TreeHash $Profile) 'consent refusal leaves profile tree unchanged'

  # 3. Fresh install of v1.
  Write-Output '## fresh install'
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV1) + $UserArgs)
  Assert-Equal 0 $r.exit 'fresh install exits 0'
  Assert-Equal 'installed' $r.report.status 'fresh install status'
  Assert-True ($r.report.installed -and $r.report.writes_performed) 'fresh install reports installed and wrote'
  Assert-Equal 0 (@($r.report.conflicts).Count) 'fresh install has no conflicts'
  $V1Version = [string]$r.report.version
  $V1Payload = @($r.report.payload)
  Assert-PayloadMatches $InstallDir $V1Payload $SourceV1 'v1'
  $inventoryPath = Join-Path $InstallDir 'aw-swe-inventory.json'
  Assert-True (Test-Path -LiteralPath $inventoryPath -PathType Leaf) 'inventory exists under managed location'
  $inventory = Get-Content -LiteralPath $inventoryPath -Raw | ConvertFrom-Json
  Assert-Equal 'aw-swe-omp-install-inventory/1' $inventory.schema 'inventory schema'
  Assert-Equal $InstallDir ([string]$inventory.destination) 'inventory records destination'
  Assert-Equal @($V1Payload).Count @($inventory.files).Count 'inventory lists every payload file'
  Assert-Equal $false $inventory.disabled 'inventory enabled after install'
  Assert-Equal $false (Test-Path -LiteralPath (Join-Path $Project '.omp')) 'project scope untouched by user install'
  foreach ($file in $ConfigFiles) { Assert-Equal $FixedHashesBefore[$file] (Get-Sha256 $file) "unchanged after install: $(Split-Path -Leaf $file)" }

  # 4. Idempotent reinstall.
  Write-Output '## idempotent reinstall'
  $installedTree = Get-TreeHash $InstallDir
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV1) + $UserArgs)
  Assert-Equal 0 $r.exit 'reinstall exits 0'
  Assert-Equal 'already_installed' $r.report.status 'reinstall is idempotent'
  Assert-True (-not $r.report.writes_performed) 'idempotent reinstall writes nothing'
  Assert-Equal $installedTree (Get-TreeHash $InstallDir) 'idempotent reinstall leaves install tree unchanged'

  # 5. Duplicate user/project destination is reported and refused.
  Write-Output '## duplicate destination'
  $profileTreeBefore = Get-TreeHash $Profile
  $projectTreeBefore = Get-TreeHash $Project
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV1) + $ProjectArgs)
  Assert-Equal 3 $r.exit 'duplicate project install exits 3'
  Assert-Equal 'conflict' $r.report.status 'duplicate reports conflict status'
  Assert-HasCode $r.report.conflicts 'duplicate_destination' 'duplicate destination conflict code'
  Assert-True (-not $r.report.writes_performed) 'duplicate install writes nothing'
  Assert-True (-not (Test-Path -LiteralPath (Join-Path $Project '.omp'))) 'duplicate install creates no project copy'
  Assert-Equal $profileTreeBefore (Get-TreeHash $Profile) 'duplicate refusal leaves user copy untouched'
  Assert-Equal $projectTreeBefore (Get-TreeHash $Project) 'duplicate refusal leaves project untouched'

  # 6. Normal upgrade v1 -> v2 with preserved unowned files.
  Write-Output '## upgrade'
  $userNote = Join-Path $InstallDir 'user-notes.txt'
  Set-Content -LiteralPath $userNote -Value 'keep me' -NoNewline
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV2) + $UserArgs)
  Assert-Equal 0 $r.exit 'upgrade exits 0'
  Assert-Equal 'upgraded' $r.report.status 'upgrade status'
  Assert-True ($r.report.writes_performed -and $r.report.backup_available) 'upgrade wrote and recorded backup'
  $V2Version = [string]$r.report.version
  $V2Payload = @($r.report.payload)
  Assert-True ($V2Version -ne $V1Version) 'upgrade changes payload version'
  Assert-PayloadMatches $InstallDir $V2Payload $SourceV2 'v2'
  Assert-Equal 'keep me' (Get-Content -LiteralPath $userNote -Raw) 'unowned file preserved across upgrade'
  $inventory = Get-Content -LiteralPath $inventoryPath -Raw | ConvertFrom-Json
  Assert-Equal $V2Version ([string]$inventory.version) 'inventory version matches v2'
  Assert-True ($null -ne $inventory.backup_slot) 'upgrade records rollback backup slot'
  foreach ($file in $ConfigFiles) { Assert-Equal $FixedHashesBefore[$file] (Get-Sha256 $file) "unchanged after upgrade: $(Split-Path -Leaf $file)" }
  $backupSlot = [string]$inventory.backup_slot

  # 7. Modified destination file blocks upgrade and is preserved + reported.
  Write-Output '## modified-file conflict'
  $observerPath = Join-Path $InstallDir 'observer.ts'
  $userEdit = (Get-Content -LiteralPath $observerPath -Raw) + "`n// user edit`n"
  Set-Content -LiteralPath $observerPath -Value $userEdit -NoNewline
  $userEditHash = Get-Sha256 $observerPath
  $modifiedTree = Get-TreeHash $InstallDir
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV2) + $UserArgs)
  Assert-Equal 3 $r.exit 'upgrade with modified file exits 3'
  Assert-Equal 'conflict' $r.report.status 'modified file reports conflict'
  Assert-HasCode $r.report.conflicts 'modified_files' 'modified_files conflict code'
  Assert-True (-not $r.report.writes_performed) 'modified-file conflict writes nothing'
  Assert-Equal $userEditHash (Get-Sha256 $observerPath) 'user-modified file preserved'
  Assert-Equal $modifiedTree (Get-TreeHash $InstallDir) 'modified-file conflict leaves install tree unchanged'
  $r = Invoke-Installer (@('-Action', 'Preview') + $UserArgs)
  Assert-Equal 0 $r.exit 'preview with modified file exits 0'
  Assert-HasCode $r.report.conflicts 'modified_files' 'preview reports modified_files'
  Assert-Equal $modifiedTree (Get-TreeHash $InstallDir) 'preview leaves modified install tree unchanged'
  Copy-Item -LiteralPath (Join-Path $SourceV2 'observer.ts') -Destination $observerPath -Force
  $deletedOwned = Join-Path $InstallDir 'status.ts'
  $deletedBytes = [IO.File]::ReadAllBytes($deletedOwned)
  Remove-Item -LiteralPath $deletedOwned -Force
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV2) + $UserArgs)
  Assert-Equal 3 $r.exit 'upgrade with missing owned file exits 3'
  Assert-HasCode $r.report.conflicts 'missing_files' 'missing owned file conflict code'
  Assert-True (-not (Test-Path -LiteralPath $deletedOwned)) 'deleted owned file is not recreated without user action'
  $r = Invoke-Installer (@('-Action', 'Preview') + $UserArgs)
  Assert-HasCode $r.report.conflicts 'missing_files' 'preview reports missing_files'
  [IO.File]::WriteAllBytes($deletedOwned, $deletedBytes)

  # 8. Rollback restores v1.
  Write-Output '## rollback'
  $r = Invoke-Installer (@('-Action', 'Rollback', '-Consent') + $UserArgs)
  Assert-Equal 0 $r.exit 'rollback exits 0'
  Assert-Equal 'rolled_back' $r.report.status 'rollback status'
  Assert-Equal $V1Version ([string]$r.report.version) 'rollback restores v1 version'
  Assert-Equal $false $r.report.backup_available 'rollback consumes backup'
  Assert-PayloadMatches $InstallDir $V1Payload $SourceV1 'rollback-v1'
  Assert-True (Test-Path -LiteralPath $userNote -PathType Leaf) 'unowned file preserved across rollback'
  $r = Invoke-Installer (@('-Action', 'Rollback', '-Consent') + $UserArgs)
  Assert-Equal 4 $r.exit 'rollback without backup exits 4'
  Assert-Equal 'no_backup' $r.report.status 'second rollback reports no_backup'

  # 9. Upgrade to v2 again, then interrupted rollback -> preview no-write -> reinstall recovers.
  Write-Output '## interrupted rollback'
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV2) + $UserArgs)
  Assert-Equal 0 $r.exit 'second upgrade exits 0'
  $r = Invoke-Installer (@('-Action', 'Rollback', '-Consent', '-SimulateInterrupt', 'mid-rollback') + $UserArgs)
  Assert-Equal 70 $r.exit 'interrupted rollback exits 70'
  Assert-True (Test-Path -LiteralPath (Join-Path $InstallDir '.aw-swe-state\journal.json')) 'interrupted rollback leaves a journal'
  $interruptedTree = Get-TreeHash $InstallDir
  $r = Invoke-Installer (@('-Action', 'Preview') + $UserArgs)
  Assert-Equal 0 $r.exit 'preview with pending rollback journal exits 0'
  Assert-Equal 'rollback' ([string]$r.report.pending_transaction.operation) 'preview reports pending rollback transaction'
  Assert-True (-not $r.report.writes_performed) 'preview with pending journal writes nothing'
  Assert-Equal $interruptedTree (Get-TreeHash $InstallDir) 'preview does not recover or mutate interrupted state'
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV2) + $UserArgs)
  Assert-Equal 0 $r.exit 'reinstall after interrupted rollback exits 0'
  Assert-Equal 'rollback' ([string]$r.report.recovered.operation) 'reinstall recovers interrupted rollback first'
  Assert-Equal 'restored' ([string]$r.report.recovered.outcome) 'interrupted rollback restored previous state'
  Assert-Equal 'already_installed' $r.report.status 'reinstall after rollback recovery is idempotent'
  Assert-Equal $V2Version ([string]$r.report.version) 'recovery returned to v2 before reinstall'
  Assert-True ($r.report.backup_available) 'rollback backup preserved by recovery'
  Assert-True (-not (Test-Path -LiteralPath (Join-Path $InstallDir '.aw-swe-state\staging'))) 'staging cleaned after recovery'
  Assert-True (-not (Test-Path -LiteralPath (Join-Path $InstallDir '.aw-swe-state\tx-backup'))) 'tx-backup cleaned after recovery'
  Assert-PayloadMatches $InstallDir $V2Payload $SourceV2 'recovered-v2'
  $r = Invoke-Installer (@('-Action', 'Rollback', '-Consent') + $UserArgs)
  Assert-Equal 0 $r.exit 'clean rollback after recovery exits 0'
  Assert-Equal $V1Version ([string]$r.report.version) 'clean rollback after recovery restores v1'

  # 10. Interrupted upgrade (mid-apply) then upgrade recovers to v1 and completes v2.
  Write-Output '## interrupted upgrade'
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV2, '-SimulateInterrupt', 'mid-apply') + $UserArgs)
  Assert-Equal 70 $r.exit 'interrupted upgrade exits 70'
  Assert-True (Test-Path -LiteralPath (Join-Path $InstallDir '.aw-swe-state\journal.json')) 'interrupted upgrade leaves a journal'
  $interruptedTree = Get-TreeHash $InstallDir
  $r = Invoke-Installer (@('-Action', 'Preview') + $UserArgs)
  Assert-Equal 'upgrade' ([string]$r.report.pending_transaction.operation) 'preview reports pending upgrade transaction'
  Assert-Equal $interruptedTree (Get-TreeHash $InstallDir) 'preview leaves interrupted upgrade unchanged'
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV2) + $UserArgs)
  Assert-Equal 0 $r.exit 'upgrade after interruption exits 0'
  Assert-Equal 'upgrade' ([string]$r.report.recovered.operation) 'upgrade recovery operation'
  Assert-Equal 'upgraded' $r.report.status 'upgrade proceeds after recovery'
  Assert-Equal $V2Version ([string]$r.report.version) 'upgrade after recovery installs v2'
  Assert-PayloadMatches $InstallDir $V2Payload $SourceV2 'post-recovery-v2'

  # 11. Interrupted uninstall (cleanup) -> preview no-write -> reinstall completes cleanup then installs.
  Write-Output '## interrupted uninstall'
  $r = Invoke-Installer (@('-Action', 'Uninstall', '-Consent', '-SimulateInterrupt', 'mid-uninstall') + $UserArgs)
  Assert-Equal 70 $r.exit 'interrupted uninstall exits 70'
  Assert-True (Test-Path -LiteralPath (Join-Path $InstallDir '.aw-swe-state\journal.json')) 'interrupted uninstall leaves a journal'
  $interruptedTree = Get-TreeHash $InstallDir
  $r = Invoke-Installer (@('-Action', 'Preview') + $UserArgs)
  Assert-Equal 0 $r.exit 'preview with pending uninstall exits 0'
  Assert-Equal 'uninstall' ([string]$r.report.pending_transaction.operation) 'preview reports pending uninstall transaction'
  Assert-Equal $interruptedTree (Get-TreeHash $InstallDir) 'preview leaves interrupted uninstall unchanged'
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV1) + $UserArgs)
  Assert-Equal 0 $r.exit 'reinstall after interrupted cleanup exits 0'
  Assert-Equal 'uninstall' ([string]$r.report.recovered.operation) 'reinstall recovers interrupted uninstall'
  Assert-Equal 'completed_uninstall' ([string]$r.report.recovered.outcome) 'interrupted uninstall cleanup completed'
  Assert-Equal 'installed' $r.report.status 'reinstall installs fresh v1 after cleanup'
  Assert-Equal $V1Version ([string]$r.report.version) 'reinstall after cleanup is v1'
  Assert-PayloadMatches $InstallDir $V1Payload $SourceV1 'after-cleanup-v1'
  Assert-True (Test-Path -LiteralPath $userNote -PathType Leaf) 'unowned file survived interrupted cleanup and reinstall'

  # 12. Fresh install interrupted after journaling is restored before a clean retry.
  Write-Output '## interrupted fresh install'
  $freshProfile = Join-Path $Scratch 'profile-fresh'
  New-Item -ItemType Directory -Path (Join-Path $freshProfile 'extensions') | Out-Null
  Set-Content -LiteralPath (Join-Path $freshProfile 'config.yml') -Value "sentinel: fresh`n" -NoNewline
  $freshConfigHash = Get-Sha256 (Join-Path $freshProfile 'config.yml')
  $freshInstallDir = Join-Path $freshProfile 'extensions\aw-swe'
  $r = Invoke-Installer @('-Action', 'Install', '-Consent', '-Scope', 'User', '-AgentDir', $freshProfile, '-SourceDir', $SourceV1, '-SimulateInterrupt', 'after-journal')
  Assert-Equal 70 $r.exit 'fresh install interrupted after journal exits 70'
  Assert-True (Test-Path -LiteralPath (Join-Path $freshInstallDir '.aw-swe-state\journal.json')) 'fresh interruption leaves a journal'
  $freshInterruptedTree = Get-TreeHash $freshProfile
  $r = Invoke-Installer @('-Action', 'Preview', '-Scope', 'User', '-AgentDir', $freshProfile)
  Assert-Equal 'install' ([string]$r.report.pending_transaction.operation) 'preview reports pending fresh install'
  Assert-Equal $freshInterruptedTree (Get-TreeHash $freshProfile) 'preview leaves interrupted fresh install unchanged'
  $r = Invoke-Installer @('-Action', 'Install', '-Consent', '-Scope', 'User', '-AgentDir', $freshProfile, '-SourceDir', $SourceV1)
  Assert-Equal 0 $r.exit 'fresh reinstall after interruption exits 0'
  Assert-Equal 'install' ([string]$r.report.recovered.operation) 'fresh reinstall recovers interrupted install'
  Assert-Equal 'installed' $r.report.status 'fresh reinstall installs after recovery'
  Assert-Equal $V1Version ([string]$r.report.version) 'fresh reinstall installs v1 payload'
  Assert-PayloadMatches $freshInstallDir $V1Payload $SourceV1 'fresh-recovered'
  Assert-Equal $freshConfigHash (Get-Sha256 (Join-Path $freshProfile 'config.yml')) 'fresh profile user config untouched'
  $r = Invoke-Installer @('-Action', 'Uninstall', '-Consent', '-Scope', 'User', '-AgentDir', $freshProfile)
  Assert-Equal 0 $r.exit 'fresh profile uninstall exits 0'
  Assert-True (-not (Test-Path -LiteralPath $freshInstallDir)) 'fresh profile uninstall removes managed directory'
  # 13. Disable/enable toggles only the loader entry.
  Write-Output '## disable and enable'
  $entryPath = Join-Path $InstallDir 'index.ts'
  $entryHash = Get-Sha256 $entryPath
  $r = Invoke-Installer (@('-Action', 'Disable', '-Consent') + $UserArgs)
  Assert-Equal 0 $r.exit 'disable exits 0'
  Assert-Equal 'disabled' $r.report.status 'disable status'
  Assert-True ($r.report.disabled -and -not (Test-Path -LiteralPath $entryPath)) 'disable hides loader entry'
  Assert-True (Test-Path -LiteralPath (Join-Path $InstallDir '.aw-swe-state\disabled-index.ts')) 'disable keeps entry in managed state'
  $r = Invoke-Installer (@('-Action', 'Disable', '-Consent') + $UserArgs)
  Assert-Equal 'already_disabled' $r.report.status 'second disable is idempotent'
  $r = Invoke-Installer (@('-Action', 'Enable', '-Consent') + $UserArgs)
  Assert-Equal 0 $r.exit 'enable exits 0'
  Assert-Equal 'enabled' $r.report.status 'enable status'
  Assert-Equal $entryHash (Get-Sha256 $entryPath) 'enable restores verified entry'
  Assert-True (-not (Test-Path -LiteralPath (Join-Path $InstallDir '.aw-swe-state'))) 'empty managed state removed after enable'

  # 14. Out-of-scope inventory path is refused; outside file untouched; no partial deletion.
  Write-Output '## out-of-scope inventory path'
  $escapeFile = Join-Path $Profile 'extensions\escape.txt'
  Set-Content -LiteralPath $escapeFile -Value 'outside install dir sentinel' -NoNewline
  $escapeHash = Get-Sha256 $escapeFile
  $inventoryBackup = Join-Path $Scratch 'inventory-backup.json'
  Copy-Item -LiteralPath $inventoryPath -Destination $inventoryBackup -Force
  $installedBefore = Get-TreeHash $InstallDir
  $tampered = Get-Content -LiteralPath $inventoryPath -Raw | ConvertFrom-Json
  $tampered.files[0].path = '../escape.txt'
  $tampered.files[0].sha256 = $escapeHash
  $tampered.files[0].bytes = (Get-Item -LiteralPath $escapeFile).Length
  $tampered | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $inventoryPath -NoNewline
  $tamperedTree = Get-TreeHash $InstallDir
  $r = Invoke-Installer (@('-Action', 'Uninstall', '-Consent') + $UserArgs)
  Assert-Equal 3 $r.exit 'uninstall with escaping inventory path exits 3'
  Assert-Equal 'conflict' $r.report.status 'escaping path reports conflict'
  Assert-HasCode $r.report.conflicts 'inventory_invalid' 'escaping path inventory_invalid code'
  Assert-Equal $escapeHash (Get-Sha256 $escapeFile) 'outside-of-scope file preserved'
  Assert-Equal $tamperedTree (Get-TreeHash $InstallDir) 'escaping path refusal deletes nothing'
  Copy-Item -LiteralPath $inventoryBackup -Destination $inventoryPath -Force
  Assert-Equal $installedBefore (Get-TreeHash $InstallDir) 'restored inventory matches installed tree'

  # 15. Junction planted at an owned path is refused, never followed.
  Write-Output '## junction at owned path'
  $outsideDir = Join-Path $Scratch 'outside-target'
  New-Item -ItemType Directory -Path $outsideDir | Out-Null
  Set-Content -LiteralPath (Join-Path $outsideDir 'secret.txt') -Value 'outside sentinel' -NoNewline
  $outsideTree = Get-TreeHash $outsideDir
  $renderPath = Join-Path $InstallDir 'status-render.ts'
  Remove-Item -LiteralPath $renderPath -Force
  New-Item -ItemType Junction -Path $renderPath -Target $outsideDir | Out-Null
  $filesBefore = @(Get-ChildItem -LiteralPath $InstallDir -Force | Where-Object { $_.Name -notin @('.aw-swe-state', 'aw-swe-inventory.json') }).Count
  $r = Invoke-Installer (@('-Action', 'Uninstall', '-Consent') + $UserArgs)
  Assert-Equal 3 $r.exit 'uninstall with junction at owned path exits 3'
  Assert-HasCode $r.report.conflicts 'unsafe_path' 'junction refused as unsafe_path'
  Assert-True (-not $r.report.writes_performed) 'junction refusal writes nothing'
  Assert-Equal $outsideTree (Get-TreeHash $outsideDir) 'junction target outside scope untouched'
  Assert-Equal $filesBefore @(Get-ChildItem -LiteralPath $InstallDir -Force | Where-Object { $_.Name -notin @('.aw-swe-state', 'aw-swe-inventory.json') }).Count 'junction refusal leaves other owned files intact'
  [IO.Directory]::Delete($renderPath, $false)
  Copy-Item -LiteralPath (Join-Path $SourceV1 'status-render.ts') -Destination $renderPath -Force

  # 16. Fresh destination that is a junction is refused before any write.
  Write-Output '## junction destination'
  $junctionProfile = Join-Path $Scratch 'profile-junction'
  $junctionOutside = Join-Path $Scratch 'junction-outside'
  New-Item -ItemType Directory -Path (Join-Path $junctionProfile 'extensions'), $junctionOutside | Out-Null
  Set-Content -LiteralPath (Join-Path $junctionOutside 'keep.txt') -Value 'keep' -NoNewline
  $junctionOutsideTree = Get-TreeHash $junctionOutside
  New-Item -ItemType Junction -Path (Join-Path $junctionProfile 'extensions\aw-swe') -Target $junctionOutside | Out-Null
  $r = Invoke-Installer @('-Action', 'Install', '-Consent', '-Scope', 'User', '-AgentDir', $junctionProfile, '-SourceDir', $SourceV1)
  Assert-Equal 3 $r.exit 'install into junction destination exits 3'
  Assert-HasCode $r.report.conflicts 'reparse_point_refused' 'junction destination refused'
  Assert-Equal $junctionOutsideTree (Get-TreeHash $junctionOutside) 'junction destination target untouched'
  Assert-True (-not $r.report.writes_performed) 'junction destination install writes nothing'

  # 17. Uninstall preserves modified owned files and unowned files, removes the rest.
  Write-Output '## uninstall preservation'
  $observerPath = Join-Path $InstallDir 'observer.ts'
  Add-Content -LiteralPath $observerPath -Value "`n// user edit before uninstall`n" -NoNewline
  $userModifiedHash = Get-Sha256 $observerPath
  $r = Invoke-Installer (@('-Action', 'Uninstall', '-Consent') + $UserArgs)
  Assert-Equal 0 $r.exit 'uninstall exits 0'
  Assert-Equal 'uninstalled_with_preserved' $r.report.status 'uninstall reports preserved files'
  Assert-Equal (@($V1Payload).Count - 1) (@($r.report.removed).Count) 'uninstall removes every hash-matched owned file'
  Assert-True (@($r.report.preserved_modified) -contains 'observer.ts') 'modified file reported preserved'
  Assert-True (@($r.report.preserved_unowned) -contains 'user-notes.txt') 'unowned file reported preserved'
  Assert-Equal $userModifiedHash (Get-Sha256 $observerPath) 'modified owned file preserved with user bytes'
  Assert-True (Test-Path -LiteralPath $userNote -PathType Leaf) 'unowned file preserved on disk'
  Assert-True (-not (Test-Path -LiteralPath $inventoryPath)) 'uninstall removes inventory'
  Assert-True (-not (Test-Path -LiteralPath (Join-Path $InstallDir '.aw-swe-state'))) 'uninstall removes managed state'
  Assert-True (-not (Test-Path -LiteralPath (Join-Path $InstallDir 'status.ts'))) 'uninstall removes unmodified owned file'
  $r = Invoke-Installer (@('-Action', 'Uninstall', '-Consent') + $UserArgs)
  Assert-Equal 0 $r.exit 'second uninstall exits 0'
  Assert-Equal 'not_installed' $r.report.status 'second uninstall reports not_installed'
  $r = Invoke-Installer (@('-Action', 'Rollback', '-Consent') + $UserArgs)
  Assert-Equal 4 $r.exit 'rollback after uninstall exits 4'
  Assert-Equal 'not_installed' $r.report.status 'rollback after uninstall reports not_installed'

  # 18. Both-present loader entry: restored root copy while inventory is disabled.
  Write-Output '## dual loader entry'
  $dualProfile = Join-Path $Scratch 'profile-dual'
  New-Item -ItemType Directory -Path (Join-Path $dualProfile 'extensions') | Out-Null
  $dualArgs = @('-Scope', 'User', '-AgentDir', $dualProfile)
  $dualInstallDir = Join-Path $dualProfile 'extensions\aw-swe'
  $dualRootEntry = Join-Path $dualInstallDir 'index.ts'
  $dualDisabledEntry = Join-Path $dualInstallDir '.aw-swe-state\disabled-index.ts'
  $dualInventoryPath = Join-Path $dualInstallDir 'aw-swe-inventory.json'
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV1) + $dualArgs)
  Assert-Equal 0 $r.exit 'dual-profile initial install exits 0'
  $r = Invoke-Installer (@('-Action', 'Disable', '-Consent') + $dualArgs)
  Assert-Equal 0 $r.exit 'dual-profile disable exits 0'
  Copy-Item -LiteralPath $dualDisabledEntry -Destination $dualRootEntry -Force
  $dualIdenticalHash = Get-Sha256 $dualRootEntry
  $dualTree = Get-TreeHash $dualInstallDir
  $r = Invoke-Installer (@('-Action', 'Preview') + $dualArgs)
  Assert-Equal 0 $r.exit 'both-present preview exits 0'
  Assert-Equal 'preview_conflict' $r.report.status 'both-present preview reports conflict'
  Assert-HasCode $r.report.conflicts 'entry_conflict' 'both-present preview entry_conflict'
  Assert-Equal $dualTree (Get-TreeHash $dualInstallDir) 'both-present preview writes nothing'
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV1) + $dualArgs)
  Assert-Equal 3 $r.exit 'reinstall with both-present identical root exits 3'
  Assert-Equal 'conflict' $r.report.status 'both-present reinstall conflict status'
  Assert-HasCode $r.report.conflicts 'entry_conflict' 'both-present reinstall entry_conflict'
  Assert-True (-not $r.report.writes_performed) 'both-present reinstall writes nothing'
  Assert-Equal $dualIdenticalHash (Get-Sha256 $dualRootEntry) 'both-present reinstall preserves identical root bytes'
  Assert-Equal $dualTree (Get-TreeHash $dualInstallDir) 'both-present reinstall leaves tree unchanged'
  Assert-True (-not (Test-Path -LiteralPath (Join-Path $dualInstallDir '.aw-swe-state\journal.json'))) 'both-present reinstall leaves no journal'
  $r = Invoke-Installer (@('-Action', 'Uninstall', '-Consent') + $dualArgs)
  Assert-Equal 0 $r.exit 'uninstall with both-present identical root exits 0'
  Assert-Equal 'uninstalled' $r.report.status 'uninstall removes hash-matched dual entry cleanly'
  Assert-True (@($r.report.notes) -contains 'removed_root_entry_copy:index.ts') 'uninstall reports removed root entry copy'
  Assert-Equal (@($V1Payload).Count) (@($r.report.removed).Count) 'both-present identical uninstall removes all owned files'
  Assert-True (-not (Test-Path -LiteralPath $dualRootEntry)) 'both-present identical uninstall removes loadable root entry'
  Assert-True (-not (Test-Path -LiteralPath $dualInstallDir)) 'both-present identical uninstall removes managed directory'
  Assert-True (-not (Test-Path -LiteralPath $dualInventoryPath)) 'both-present identical uninstall removes inventory'

  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV1) + $dualArgs)
  Assert-Equal 0 $r.exit 'dual-profile reinstall exits 0'
  $r = Invoke-Installer (@('-Action', 'Disable', '-Consent') + $dualArgs)
  Assert-Equal 0 $r.exit 'dual-profile second disable exits 0'
  Copy-Item -LiteralPath $dualDisabledEntry -Destination $dualRootEntry -Force
  Add-Content -LiteralPath $dualRootEntry -Value "`n// user root edit`n" -NoNewline
  $dualModifiedHash = Get-Sha256 $dualRootEntry
  $dualTree = Get-TreeHash $dualInstallDir
  $r = Invoke-Installer (@('-Action', 'Preview') + $dualArgs)
  Assert-HasCode $r.report.conflicts 'entry_conflict' 'both-present modified preview entry_conflict'
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV1) + $dualArgs)
  Assert-Equal 3 $r.exit 'reinstall with both-present modified root exits 3'
  Assert-Equal 'conflict' $r.report.status 'both-present modified reinstall conflict'
  Assert-True (-not $r.report.writes_performed) 'both-present modified reinstall writes nothing'
  Assert-Equal $dualModifiedHash (Get-Sha256 $dualRootEntry) 'both-present modified reinstall preserves root bytes'
  Assert-Equal $dualTree (Get-TreeHash $dualInstallDir) 'both-present modified reinstall leaves tree unchanged'
  Assert-True (-not (Test-Path -LiteralPath (Join-Path $dualInstallDir '.aw-swe-state\journal.json'))) 'both-present modified reinstall leaves no journal'
  $r = Invoke-Installer (@('-Action', 'Uninstall', '-Consent') + $dualArgs)
  Assert-Equal 0 $r.exit 'uninstall with both-present modified root exits 0'
  Assert-Equal 'uninstalled_with_preserved' $r.report.status 'uninstall with modified root does not claim clean load-safe state'
  Assert-True (@($r.report.preserved_modified) -contains 'index.ts') 'modified root entry reported preserved_modified'
  Assert-True (@($r.report.notes) -contains 'loader_entry_remains:index.ts') 'uninstall notes remaining loader entry'
  Assert-Equal $dualModifiedHash (Get-Sha256 $dualRootEntry) 'modified root entry preserved with user bytes'
  Assert-True (-not (Test-Path -LiteralPath $dualDisabledEntry)) 'owned disabled entry removed while modified root preserved'
  Assert-True (-not (Test-Path -LiteralPath $dualInventoryPath)) 'uninstall removes inventory while preserving root'
  Assert-True (-not (Test-Path -LiteralPath (Join-Path $dualInstallDir '.aw-swe-state'))) 'uninstall removes state dir after deleting disabled copy'
  Remove-Item -LiteralPath $dualRootEntry -Force
  Remove-Item -LiteralPath $dualInstallDir -Force

  # 18b. Recovery-conflict path preserves an identical restored root copy and reports it.
  Write-Output '## recovery conflict preserves root copy'
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV1) + $dualArgs)
  Assert-Equal 0 $r.exit 'dual-profile recovery setup install exits 0'
  $r = Invoke-Installer (@('-Action', 'Disable', '-Consent') + $dualArgs)
  Copy-Item -LiteralPath $dualDisabledEntry -Destination $dualRootEntry -Force
  $recoveryRootHash = Get-Sha256 $dualRootEntry
  . (Join-Path $RepoRoot 'integrations\omp\install-extension-core.ps1')
  $dualCtx = @{ InstallDir = $dualInstallDir; StateDir = (Join-Path $dualInstallDir '.aw-swe-state') }
  $dualInv = Get-Content -LiteralPath $dualInventoryPath -Raw | ConvertFrom-Json
  $afterInv = Copy-InventoryShape $dualInv $false $null ([DateTime]::UtcNow.ToString('yyyy-MM-ddTHH:mm:ssZ'))
  $legacyJournal = [pscustomobject]@{ schema = $script:JournalSchema; operation = 'upgrade'; before_inventory = $dualInv; after_inventory = $afterInv; after_payload = @($dualInv.files) }
  $restored = Restore-BeforeState $dualCtx $legacyJournal
  Assert-True (@($restored.conflicts) -contains 'recovery_conflict:index.ts') 'recovery reports recovery_conflict for restored root copy'
  Assert-Equal $recoveryRootHash (Get-Sha256 $dualRootEntry) 'recovery preserves identical restored root copy'
  Assert-True (Test-Path -LiteralPath $dualDisabledEntry) 'recovery keeps owned disabled entry'
  $r = Invoke-Installer (@('-Action', 'Uninstall', '-Consent') + $dualArgs)
  Assert-Equal 0 $r.exit 'cleanup uninstall after recovery-conflict check exits 0'
  Assert-True (@($r.report.notes) -contains 'removed_root_entry_copy:index.ts') 'cleanup removes hash-matched root copy'
  Assert-True (-not (Test-Path -LiteralPath $dualRootEntry)) 'cleanup removes restored root copy'

  # 19. Inventory validation: payload digest recomputed and reserved state paths case-insensitive.
  Write-Output '## inventory validation'
  $tamperProfile = Join-Path $Scratch 'profile-tamper'
  New-Item -ItemType Directory -Path (Join-Path $tamperProfile 'extensions') | Out-Null
  $tamperArgs = @('-Scope', 'User', '-AgentDir', $tamperProfile)
  $tamperInstallDir = Join-Path $tamperProfile 'extensions\aw-swe'
  $tamperInventory = Join-Path $tamperInstallDir 'aw-swe-inventory.json'
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV1) + $tamperArgs)
  Assert-Equal 0 $r.exit 'tamper profile install exits 0'
  $inventoryBackup2 = Join-Path $Scratch 'inventory-backup-2.json'
  Copy-Item -LiteralPath $tamperInventory -Destination $inventoryBackup2 -Force
  $zeroed = Get-Content -LiteralPath $tamperInventory -Raw | ConvertFrom-Json
  $zeroed.version = ('0' * 64)
  $zeroed.payload_sha256 = ('0' * 64)
  $zeroed | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $tamperInventory -NoNewline
  $tamperTree = Get-TreeHash $tamperInstallDir
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV1) + $tamperArgs)
  Assert-Equal 3 $r.exit 'zeroed inventory digest reinstall exits 3'
  Assert-Equal 'conflict' $r.report.status 'zeroed inventory digest reports conflict'
  Assert-HasCode $r.report.conflicts 'inventory_invalid' 'zeroed digest inventory_invalid code'
  Assert-True ([string]$r.report.conflicts[0].detail -match 'payload digest') 'zeroed digest reports payload digest detail'
  Assert-True (-not $r.report.writes_performed) 'zeroed digest reinstall writes nothing'
  Assert-Equal $tamperTree (Get-TreeHash $tamperInstallDir) 'zeroed digest reinstall leaves tree unchanged'
  $r = Invoke-Installer (@('-Action', 'Preview') + $tamperArgs)
  Assert-HasCode $r.report.conflicts 'inventory_invalid' 'preview reports zeroed digest inventory_invalid'
  Copy-Item -LiteralPath $inventoryBackup2 -Destination $tamperInventory -Force
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV1) + $tamperArgs)
  Assert-Equal 'already_installed' $r.report.status 'restored inventory revalidates as already_installed'

  $evilPath = Join-Path $tamperInstallDir '.aw-swe-state\evil.txt'
  New-Item -ItemType Directory -Path (Join-Path $tamperInstallDir '.aw-swe-state') | Out-Null
  Set-Content -LiteralPath $evilPath -Value 'reserved state sentinel' -NoNewline
  $evilHash = Get-Sha256 $evilPath
  $tampered = Get-Content -LiteralPath $tamperInventory -Raw | ConvertFrom-Json
  $tampered.files[0].path = '.AW-SWE-STATE/evil.txt'
  $tampered.files[0].sha256 = $evilHash
  $tampered.files[0].bytes = (Get-Item -LiteralPath $evilPath).Length
  $tampered | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $tamperInventory -NoNewline
  $tamperTree = Get-TreeHash $tamperInstallDir
  $r = Invoke-Installer (@('-Action', 'Uninstall', '-Consent') + $tamperArgs)
  Assert-Equal 3 $r.exit 'uppercase reserved state path uninstall exits 3'
  Assert-Equal 'conflict' $r.report.status 'uppercase reserved state path reports conflict'
  Assert-HasCode $r.report.conflicts 'inventory_invalid' 'uppercase reserved state path inventory_invalid code'
  Assert-True ([string]$r.report.conflicts[0].detail -match 'reserved file path') 'uppercase reserved state path reports reserved detail'
  Assert-Equal $evilHash (Get-Sha256 $evilPath) 'uppercase reserved path target preserved'
  Assert-Equal $tamperTree (Get-TreeHash $tamperInstallDir) 'uppercase reserved path refusal deletes nothing'
  Copy-Item -LiteralPath $inventoryBackup2 -Destination $tamperInventory -Force
  Remove-Item -LiteralPath $evilPath -Force
  Remove-Item -LiteralPath (Join-Path $tamperInstallDir '.aw-swe-state') -Force
  $r = Invoke-Installer (@('-Action', 'Uninstall', '-Consent') + $tamperArgs)
  Assert-Equal 0 $r.exit 'tamper profile cleanup uninstall exits 0'
  Assert-True (-not (Test-Path -LiteralPath $tamperInstallDir)) 'tamper profile cleanup removes managed directory'

  # 20. Managed destination that exists as a regular file is a preview/install conflict.
  Write-Output '## destination is a regular file'
  $fileProfile = Join-Path $Scratch 'profile-file-dest'
  New-Item -ItemType Directory -Path (Join-Path $fileProfile 'extensions') | Out-Null
  $fileDest = Join-Path $fileProfile 'extensions\aw-swe'
  Set-Content -LiteralPath $fileDest -Value 'destination file sentinel' -NoNewline
  $fileDestHash = Get-Sha256 $fileDest
  $r = Invoke-Installer @('-Action', 'Preview', '-Scope', 'User', '-AgentDir', $fileProfile)
  Assert-Equal 0 $r.exit 'regular-file destination preview exits 0'
  Assert-Equal 'preview_conflict' $r.report.status 'regular-file destination preview reports conflict'
  Assert-HasCode $r.report.conflicts 'destination_not_directory' 'regular-file destination preview conflict code'
  $r = Invoke-Installer @('-Action', 'Install', '-Consent', '-Scope', 'User', '-AgentDir', $fileProfile, '-SourceDir', $SourceV1)
  Assert-Equal 3 $r.exit 'regular-file destination install exits 3'
  Assert-Equal 'conflict' $r.report.status 'regular-file destination install reports conflict'
  Assert-HasCode $r.report.conflicts 'destination_not_directory' 'regular-file destination install conflict code'
  Assert-True (-not $r.report.writes_performed) 'regular-file destination install writes nothing'
  Assert-Equal $fileDestHash (Get-Sha256 $fileDest) 'regular-file destination bytes preserved'
  Remove-Item -LiteralPath $fileDest -Force

  # 21. Disable pre-checks the disabled destination before journaling.
  Write-Output '## disable destination precheck'
  $disableProfile = Join-Path $Scratch 'profile-disable-precheck'
  New-Item -ItemType Directory -Path (Join-Path $disableProfile 'extensions') | Out-Null
  $disableArgs = @('-Scope', 'User', '-AgentDir', $disableProfile)
  $disableInstallDir = Join-Path $disableProfile 'extensions\aw-swe'
  $disableRootEntry = Join-Path $disableInstallDir 'index.ts'
  $disableForeign = Join-Path $disableInstallDir '.aw-swe-state\disabled-index.ts'
  $disableJournal = Join-Path $disableInstallDir '.aw-swe-state\journal.json'
  $r = Invoke-Installer (@('-Action', 'Install', '-Consent', '-SourceDir', $SourceV1) + $disableArgs)
  Assert-Equal 0 $r.exit 'disable-precheck install exits 0'
  New-Item -ItemType Directory -Path (Join-Path $disableInstallDir '.aw-swe-state') | Out-Null
  Set-Content -LiteralPath $disableForeign -Value 'foreign disabled destination sentinel' -NoNewline
  $disableForeignHash = Get-Sha256 $disableForeign
  $disableRootHash = Get-Sha256 $disableRootEntry
  $disableTree = Get-TreeHash $disableInstallDir
  $r = Invoke-Installer (@('-Action', 'Disable', '-Consent') + $disableArgs)
  Assert-Equal 3 $r.exit 'disable with foreign disabled destination exits 3'
  Assert-Equal 'conflict' $r.report.status 'disable foreign destination reports conflict'
  Assert-HasCode $r.report.conflicts 'entry_conflict' 'disable foreign destination entry_conflict'
  Assert-True (-not $r.report.writes_performed) 'disable refusal writes nothing'
  Assert-True (-not (Test-Path -LiteralPath $disableJournal)) 'disable refusal strands no journal'
  Assert-Equal $disableForeignHash (Get-Sha256 $disableForeign) 'foreign disabled destination preserved'
  Assert-Equal $disableRootHash (Get-Sha256 $disableRootEntry) 'root entry preserved on disable refusal'
  Assert-Equal $disableTree (Get-TreeHash $disableInstallDir) 'disable refusal leaves tree unchanged'
  Remove-Item -LiteralPath $disableForeign -Force
  Remove-Item -LiteralPath (Join-Path $disableInstallDir '.aw-swe-state') -Force
  $r = Invoke-Installer (@('-Action', 'Disable', '-Consent') + $disableArgs)
  Assert-Equal 0 $r.exit 'disable succeeds after foreign destination removed'
  Assert-Equal 'disabled' $r.report.status 'disable succeeds with clean destination'
  $foreignState = Join-Path $disableInstallDir '.aw-swe-state\foreign.txt'
  Set-Content -LiteralPath $foreignState -Value 'foreign state sentinel' -NoNewline
  $foreignStateHash = Get-Sha256 $foreignState
  $r = Invoke-Installer (@('-Action', 'Uninstall', '-Consent') + $disableArgs)
  Assert-Equal 0 $r.exit 'uninstall with foreign state file exits 0'
  Assert-Equal 'uninstalled_with_preserved' $r.report.status 'foreign state file reported as preserved'
  Assert-True (@($r.report.preserved_unowned) -contains '.aw-swe-state/foreign.txt') 'foreign state file listed in preserved_unowned'
  Assert-Equal $foreignStateHash (Get-Sha256 $foreignState) 'foreign state file preserved on disk'
  Assert-True (-not (Test-Path -LiteralPath (Join-Path $disableInstallDir 'aw-swe-inventory.json'))) 'uninstall removes inventory with foreign state file present'
  Remove-Item -LiteralPath $foreignState -Force
  Remove-Item -LiteralPath (Join-Path $disableInstallDir '.aw-swe-state') -Force
  Remove-Item -LiteralPath $disableInstallDir -Force
  Assert-True (-not (Test-Path -LiteralPath $disableInstallDir)) 'disable-precheck profile cleanup removes managed directory'

  # 22. Final reconciliation: payload, stable installer, config, neighbor, Git hooks untouched.
  Write-Output '## reconciliation'
  Assert-Equal $RepoPayloadBefore (Get-RepoPayloadHash) 'repository OMP payload unchanged'
  Assert-Equal $StableInstallerBefore (Get-Sha256 (Join-Path $RepoRoot 'install.ps1')) 'stable install.ps1 unchanged'
  foreach ($file in $ConfigFiles) { Assert-Equal $FixedHashesBefore[$file] (Get-Sha256 $file) "unchanged at end: $(Split-Path -Leaf $file)" }
  Assert-Equal $HooksBefore (Get-TreeHash (Join-Path $Project '.git\hooks')) 'project Git hooks tree unchanged'
  Assert-Equal 1 @(Get-ChildItem -LiteralPath (Join-Path $Project '.git\hooks') -Force).Count 'no Git hook added to fixture repository'
  Assert-True (-not (Test-Path -LiteralPath (Join-Path $Project '.omp'))) 'no project extension written'
  Assert-Equal $escapeHash (Get-Sha256 $escapeFile) 'escaping file outside managed directory untouched at end'

  Write-Output ("ALL {0} CHECKS PASSED" -f $script:Checks)
} catch {
  [Console]::Error.WriteLine("FAILED: $($_.Exception.Message)")
  exit 1
} finally {
  $scratchFull = [IO.Path]::GetFullPath($Scratch)
  $tmpFull = [IO.Path]::GetFullPath($TmpRoot).TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar
  if ($scratchFull.StartsWith($tmpFull, [StringComparison]::OrdinalIgnoreCase) -and (Split-Path -Leaf $scratchFull) -like 'omp-install-lifecycle-*') {
    Get-ChildItem -LiteralPath $scratchFull -Recurse -Force -Attributes ReparsePoint -ErrorAction SilentlyContinue | ForEach-Object {
      try { if ($_.PSIsContainer -or ($_.Attributes -band [IO.FileAttributes]::Directory)) { [IO.Directory]::Delete($_.FullName, $false) } else { [IO.File]::Delete($_.FullName) } } catch { }
    }
    Remove-Item -LiteralPath $scratchFull -Recurse -Force -ErrorAction SilentlyContinue
  }
}
exit 0
