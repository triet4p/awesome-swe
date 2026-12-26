# Opt-in reference package baseline

This guide is for a user who has deliberately obtained the owner-authorized reference package and its trusted SHA-256 value. The guide does not publish or assume a ZIP is available: use these steps only after the owner has published the package and its digest. Do not treat a filename, a locally made ZIP, or the binary's version string as proof of package identity.

## What is in the package

The package is a portable, opt-in sandbox payload, not an installer. Inspect its manifest and file inventory before use. The expected replay payload contains:

- `aw-swe.exe` — the CLI executable (the binary version is reported by `--version`);
- this `BASELINE.md` guide;
- `tools/replay-baseline.ps1` and `tools/replay-support.ps1` — the replay runner and its support functions;
- `fixtures/`, including `fixtures/baseline-replay/`, plus the existing fixture inputs and `plugins/acme-tools` used by the runner.

The package version and exact contents are identified by the owner-authorized package manifest and SHA-256 digest. `aw-swe --version` identifies the binary only; it does not authenticate the ZIP. The v1 baseline binary expected by this guide is `aw-swe 1.0.4`. If the manifest/digest is unavailable, the package inventory differs unexpectedly, or the executable reports another version, stop and report the mismatch instead of continuing.

## Requirements and safety

- Windows x64 and PowerShell with `Get-FileHash` and `Expand-Archive` (Windows PowerShell 5.1 or PowerShell 7+). Before starting, run `Get-Command Get-FileHash, Expand-Archive -ErrorAction Stop`; if either command is unavailable, stop and use a PowerShell engine that provides both rather than substituting another hash path.
- Git available on `PATH`, because the runner creates disposable Git fixture repositories.
- Ruff `0.11.13` on `PATH` for the baseline fixture pin and Python pilot checks. Python is needed for the runner's plugin and skills cases.
- For any run that reaches `plugin test` or a gate, use a disposable environment with network access disabled and no real credentials, tokens, or other secrets available. The runner is not an OS network sandbox: its process environment allowlists do not disable network access. Plugin code is trusted local code and can execute. If you cannot provide the required isolation, do not run the full replay runner.

The package does not install hooks, edit a PowerShell profile, make a persistent `PATH` change, or automatically enable an integration. Do not run `install.ps1` and do not add the package directory to the user's `PATH`. Use the absolute executable path below.

## Verify, extract, and run

Obtain the expected SHA-256 from the owner-authorized package manifest or release notice, through the trusted distribution authority. Enter the full path to the ZIP and its expected 64-hex-digit SHA-256 below. The script compares the digest before it creates the destination or calls `Expand-Archive`; on mismatch it stops, and nothing is extracted.

```powershell
$Zip = (Resolve-Path -LiteralPath (Read-Host 'Full path to the reference package ZIP')).Path
$ExpectedSha256 = (Read-Host 'Trusted package SHA-256 (64 hexadecimal characters)').Trim()
if ($ExpectedSha256 -notmatch '^[0-9a-fA-F]{64}$') {
    throw 'Expected SHA-256 must contain exactly 64 hexadecimal characters.'
}
$ActualSha256 = (Get-FileHash -LiteralPath $Zip -Algorithm SHA256).Hash
if (-not [string]::Equals($ActualSha256, $ExpectedSha256, [System.StringComparison]::OrdinalIgnoreCase)) {
    throw "SHA-256 mismatch; refusing to extract. Expected $ExpectedSha256, got $ActualSha256."
}

$Dest = Join-Path ([IO.Path]::GetTempPath()) ('aw-swe-reference-' + [guid]::NewGuid().ToString('N'))
Expand-Archive -LiteralPath $Zip -DestinationPath $Dest
$Aw = (Resolve-Path -LiteralPath (Join-Path $Dest 'aw-swe.exe')).Path
$VersionOutput = (& $Aw --version | Out-String).Trim()
$VersionExit = $LASTEXITCODE
"VERSION=$VersionOutput EXIT=$VersionExit"
if ($VersionExit -ne 0 -or $VersionOutput -ne 'aw-swe 1.0.4') {
    throw 'The extracted binary is not the expected aw-swe 1.0.4; stop and report it.'
}
```

Run the runner from the extracted package. It requires absolute paths for `-Binary`, `-Scratch`, and `-Output`; scratch must be outside the extracted package root (and should be outside any source checkout). Output is separate from the package so the package remains unchanged. The full runner executes the suite, including trusted plugin and gate cases, so only run it when the safety requirements above are met.

```powershell
$Session = Join-Path ([IO.Path]::GetTempPath()) ('aw-swe-replay-' + [guid]::NewGuid().ToString('N'))
$Scratch = Join-Path $Session 'scratch'
$Output = Join-Path $Session 'output'
$Runner = Join-Path $Dest 'tools/replay-baseline.ps1'
$Shell = (Get-Process -Id $PID).Path
& $Shell -NoProfile -File $Runner -Binary $Aw -Scratch $Scratch -Output $Output
$ReplayExit = $LASTEXITCODE
"REPLAY_EXIT=$ReplayExit OUTPUT=$Output"
```

The runner makes one timestamped directory under both `$Scratch` and `$Output`. Its ledger is `replay-ledger.json` under the output run directory. Keep the ledger and any other permitted, consented evidence outside the disposable sandbox if it must be retained. The runner's exit is not the same as each measured CLI exit: runner exit `0` means its runnable case oracles matched, `1` means an observed case did not match its oracle, and `2` means setup failed. Preserve the exact output and report the runner exit; do not convert a mismatch or setup failure to a pass.

For the doctor replay, the baseline Ruff pin is exactly `0.11.13`. To measure `DOCTOR-REPLAY`, set `AW_SWE_TEST_WRONG_RUFF` to the absolute path of a trusted Ruff executable whose verified `ruff --version` is different from `ruff 0.11.13`; for example, an already measured `ruff 0.11.12`. Set the variable only in the process that launches the runner, and do not change `PATH` permanently. The runner verifies the absolute executable and version against the fixture pin, records its SHA-256, and passes the process-only variable to the doctor replay. An unset, invalid, or same-pin value leaves `DOCTOR-REPLAY` unmeasured. The stdout summary says `DOCTOR-REPLAY STATUS=UNMEASURED`, includes the reason and `expectation_met=null`, and points to the ledger. Read that status even when the runner exits `0`; exit `0` alone does not demonstrate a measured doctor replay. A valid alternate version is reported as `STATUS=MEASURED` with the actual doctor exit, version, hash and ledger path; a measured mismatch remains a mismatch and is not downgraded to unmeasured.

Set the process-only variable before invoking the runner, then remove it from the parent shell after the run:

```powershell
$env:AW_SWE_TEST_WRONG_RUFF = (Resolve-Path -LiteralPath 'C:\trusted\ruff-version\ruff.exe').Path
try {
    & $Shell -NoProfile -File $Runner -Binary $Aw -Scratch $Scratch -Output $Output
    $ReplayExit = $LASTEXITCODE
} finally {
    Remove-Item Env:AW_SWE_TEST_WRONG_RUFF -ErrorAction SilentlyContinue
}
"REPLAY_EXIT=$ReplayExit OUTPUT=$Output"
```

Preserve the exact output and report the runner exit in your cohort note.

## Read a result and record gaps
The following focused query prints the measured no-Python case and the exact recorded command output; it does not reinterpret an exit:

```powershell
$LedgerPath = (Get-ChildItem -LiteralPath $Output -Filter 'replay-ledger.json' -Recurse |
    Sort-Object LastWriteTimeUtc | Select-Object -Last 1).FullName
$Ledger = Get-Content -LiteralPath $LedgerPath -Raw | ConvertFrom-Json
$Case = $Ledger.cases | Where-Object id -eq 'CHK-PLAIN-NOPYTHON'
$Command = $Ledger.commands | Where-Object call_id -eq $Case.command_id
[pscustomobject]@{
    case = $Case.id
    expected_exit = $Case.expected_exit
    observed_exit = $Case.observed_exit
    reason = $Case.facts.reason
}
$Command.output
```

For the `check` lane, the native CLI exit is `0` for a completed non-blocking check, `1` for a completed blocking check, and `2` when the result is incomplete (for example, a required tool is missing or the plain v1 check has no changed Python files). Exit `2` is not a pass, not a blocking finding, and not “not applicable.” Use the ledger's case and command records to see the exact argv, native exit, output, and reason. For example, the runner has `CHK-PY-GREEN` and `CHK-PLAIN-NOPYTHON`; inspect the case's `observed_exit`, `facts.reason`, and matching `command_id` in `commands[]`. A plain no-Python case that reports `no changed Python files to check` remains an incomplete exit `2`; record it as such, not as a green result. If a required case did not run or its evidence is absent, record it as **not measured** and give the reason.

`audit` is report-only: an `undefined` metric with a reason means the input data did not support a measurement. It is not numeric zero and is not a gate verdict; an audit process exit `0` only says the report was produced. Likewise `skills status` compares the files listed by the last install marker; a clean marker inventory does not prove that any connector/runtime was loaded.

Use this minimum cohort note for each measured run; retain only data permitted by the cohort's consent:

```text
Binary version:
Package manifest/version and SHA-256:
Input fixture or repository/task (identify only as consent allows):
Policy/catalog/lock source and ref:
Consumer (CLI, catalog/doctor, receipt caller, plugin author, skills user, or other):
Workload (language, change size, cold/warm, runner/host, and relevant tools):
Case IDs and native exit/report location:
Cases not measured and why:
```

## Remove the sandbox

First copy out only the ledger or other evidence that the cohort permits keeping, and verify the copied file opens. Then remove only the exact generated extraction directory in `$Dest` and the exact replay session directory in `$Session`, if they still exist:

```powershell
Remove-Item -LiteralPath $Dest -Recurse -Force
Remove-Item -LiteralPath $Session -Recurse -Force
```

Do not substitute a parent directory, wildcard, checkout path, or user home path. Keep or remove the original ZIP according to the owner's retention instructions; deleting the extracted sandbox does not delete the downloaded ZIP.
