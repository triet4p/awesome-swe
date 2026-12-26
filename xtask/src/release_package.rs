//! Release packaging for the Windows x64 portable zip.
//!
//! Builds the locked release binary, stages exactly the shipped
//! payload (the executable at the zip root plus the user docs),
//! compresses it with the host's .NET zip support through
//! PowerShell (no extra crate), writes the SHA-256 sidecar in the
//! format the installer parses, and copies `install.ps1` alongside
//! the zip as a release asset. The command refuses a dirty tracked
//! tree unless `--allow-dirty` is passed, so a published asset
//! always names the commit it was built from.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

use crate::release_support::{ScratchGuard, base_command, output_text, unique_scratch_root};

/// Zip entries, relative to the zip root, in staged shape. The
/// executable sits at the root (the installer requires it there);
/// the docs keep their `docs/` prefix.
const PAYLOAD_ENTRIES: [&str; 7] = [
    "aw-swe.exe",
    "README.md",
    "CHANGELOG.md",
    "docs/cli.md",
    "docs/guide.md",
    "docs/development.md",
    "docs/rules.md",
];

const PACK_SCRIPT: &str = r#"
param(
    [Parameter(Mandatory = $true)][string]$StageDir,
    [Parameter(Mandatory = $true)][string]$ZipPath
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName 'System.IO.Compression'
Add-Type -AssemblyName 'System.IO.Compression.FileSystem'
$stage = $StageDir.TrimEnd([char[]]@('\', '/'))
if (Test-Path -LiteralPath $ZipPath) {
    Remove-Item -LiteralPath $ZipPath -Force
}
$zip = [System.IO.Compression.ZipFile]::Open(
    $ZipPath, [System.IO.Compression.ZipArchiveMode]::Create)
try {
    $files = Get-ChildItem -LiteralPath $stage -Recurse -File |
        Sort-Object { $_.FullName.Substring($stage.Length + 1) }
    foreach ($file in $files) {
        $relative = $file.FullName.Substring($stage.Length + 1).Replace('\', '/')
        $entry = $zip.CreateEntry(
            $relative, [System.IO.Compression.CompressionLevel]::Optimal)
        $entry.LastWriteTime = [System.DateTimeOffset]::new(
            1980, 1, 1, 0, 0, 0, [System.TimeSpan]::Zero)
        $input = [System.IO.File]::OpenRead($file.FullName)
        try {
            $output = $entry.Open()
            try { $input.CopyTo($output) } finally { $output.Dispose() }
        }
        finally { $input.Dispose() }
        Write-Output "ENTRY $relative"
    }
}
finally {
    $zip.Dispose()
}
"#;

/// Run the packaging command: 0 only when the zip, its checksum
/// sidecar, and the installer copy were all written and verified.
pub fn run(output: Option<String>, allow_dirty: bool) -> i32 {
    match run_inner(output, allow_dirty) {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("release-package: {err}");
            2
        }
    }
}

fn run_inner(output: Option<String>, allow_dirty: bool) -> Result<(), String> {
    if !cfg!(windows) || env::consts::ARCH != "x86_64" {
        return Err(format!(
            "release-package supports Windows x64 hosts only; this host is {} {}",
            env::consts::OS,
            env::consts::ARCH
        ));
    }
    let root = workspace_root();
    let manifest_path = root.join("Cargo.toml");
    let manifest = fs::read_to_string(&manifest_path)
        .map_err(|err| format!("could not read {}: {err}", manifest_path.display()))?;
    let version = parse_workspace_version(&manifest)?;
    validate_version(&version)?;
    let zip_name = package_file_name(&version);

    let head = git_text(&root, &["rev-parse", "HEAD"])?;
    let dirty = git_text(&root, &["status", "--porcelain", "--untracked-files=no"])?;
    let tracked_dirty = !dirty.trim().is_empty();
    if tracked_dirty && !allow_dirty {
        let shown: Vec<&str> = dirty.lines().take(20).collect();
        return Err(format!(
            "tracked working tree is dirty at {head}; commit the changes first \
             (or pass --allow-dirty to package this tree anyway).\n{}",
            shown.join("\n")
        ));
    }

    let output_dir = resolve_output_dir(&root, output.as_deref());
    fs::create_dir_all(&output_dir)
        .map_err(|err| format!("could not create {}: {err}", output_dir.display()))?;

    println!(
        "release-package: version {version}, source commit {head}{}",
        if tracked_dirty {
            " (dirty tree, --allow-dirty)"
        } else {
            ""
        }
    );
    println!("release-package: building release binary (locked)...");
    build_release(&root)?;
    let binary = root.join("target").join("release").join("aw-swe.exe");
    if !binary.is_file() {
        return Err(format!(
            "release binary is missing after the build: {}",
            binary.display()
        ));
    }

    let mut inputs: Vec<(&str, PathBuf)> = Vec::with_capacity(PAYLOAD_ENTRIES.len());
    for entry in PAYLOAD_ENTRIES {
        let source = if entry == "aw-swe.exe" {
            binary.clone()
        } else {
            root.join(entry)
        };
        if !source.is_file() {
            return Err(format!(
                "required package input is missing: {}",
                source.display()
            ));
        }
        inputs.push((entry, source));
    }
    let install_source = root.join("install.ps1");
    if !install_source.is_file() {
        return Err(format!(
            "required release asset input is missing: {}",
            install_source.display()
        ));
    }

    let scratch = unique_scratch_root("release-package")?;
    let _guard = ScratchGuard::new(scratch.clone());
    let stage = scratch.join("stage");
    for (entry, source) in &inputs {
        let destination = stage.join(entry);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)
                .map_err(|err| format!("could not create {}: {err}", parent.display()))?;
        }
        fs::copy(source, &destination).map_err(|err| {
            format!(
                "could not stage {} into {}: {err}",
                source.display(),
                destination.display()
            )
        })?;
    }

    let zip_path = output_dir.join(&zip_name);
    let entries = create_zip(&scratch, &stage, &zip_path)?;
    let mut expected: Vec<String> = PAYLOAD_ENTRIES.iter().map(|e| e.to_string()).collect();
    expected.sort();
    let mut actual = entries;
    actual.sort();
    if actual != expected {
        return Err(format!(
            "zip entry list mismatch: expected {expected:?}, got {actual:?}"
        ));
    }

    let zip_bytes = fs::read(&zip_path)
        .map_err(|err| format!("could not read {}: {err}", zip_path.display()))?;
    if zip_bytes.is_empty() {
        return Err(format!("created zip is empty: {}", zip_path.display()));
    }
    let hash = format!("{:x}", Sha256::digest(&zip_bytes));
    let sidecar_path = output_dir.join(format!("{zip_name}.sha256"));
    fs::write(&sidecar_path, sha256_line(&hash, &zip_name))
        .map_err(|err| format!("could not write {}: {err}", sidecar_path.display()))?;

    let install_copy = output_dir.join("install.ps1");
    copy_install_asset(&install_source, &install_copy)?;
    println!("release-package: wrote {}", zip_path.display());
    println!("release-package: wrote {}", sidecar_path.display());
    println!("release-package: sha256 {hash}  {zip_name}");
    println!("release-package: wrote {}", install_copy.display());
    Ok(())
}

pub(crate) fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The `[workspace.package]` version from the root manifest text.
fn parse_workspace_version(manifest: &str) -> Result<String, String> {
    let mut in_package = false;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_package = trimmed == "[workspace.package]";
            continue;
        }
        if in_package && let Some(rest) = trimmed.strip_prefix("version") {
            let value = rest.trim().strip_prefix('=').map(str::trim);
            let unquoted = value
                .and_then(|value| value.strip_prefix('"'))
                .and_then(|value| value.strip_suffix('"'));
            return unquoted
                .map(str::to_string)
                .ok_or_else(|| "workspace version is not a plain quoted string".to_string());
        }
    }
    Err("no [workspace.package] version found in the root Cargo.toml".to_string())
}

pub(crate) fn validate_version(version: &str) -> Result<(), String> {
    let valid = !version.is_empty()
        && !version.contains("..")
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    if valid {
        Ok(())
    } else {
        Err(format!(
            "invalid workspace version `{version}` for a package name"
        ))
    }
}

/// The release zip file name for a version.
fn package_file_name(version: &str) -> String {
    format!("aw-swe-cli-{version}.zip")
}

/// The checksum sidecar line the installer parses: the hash, two
/// spaces, and the zip leaf name.
pub(crate) fn sha256_line(hash: &str, zip_name: &str) -> String {
    format!("{hash}  {zip_name}\n")
}

fn copy_install_asset(source: &Path, destination: &Path) -> Result<(), String> {
    fs::copy(source, destination).map_err(|err| {
        format!(
            "could not copy {} to {}: {err}",
            source.display(),
            destination.display()
        )
    })?;
    Ok(())
}

/// `--output` resolution: a relative directory is anchored at the
/// workspace root; the default is `target/release-package`.
pub(crate) fn resolve_output_dir(root: &Path, output: Option<&str>) -> PathBuf {
    match output {
        Some(dir) if !dir.is_empty() => {
            let path = PathBuf::from(dir);
            if path.is_absolute() {
                path
            } else {
                root.join(path)
            }
        }
        _ => root.join("target").join("release-package"),
    }
}

fn cargo_program() -> PathBuf {
    env::var_os("CARGO").map_or_else(|| PathBuf::from("cargo"), PathBuf::from)
}

pub(crate) fn build_release(root: &Path) -> Result<(), String> {
    let mut command = base_command(&cargo_program());
    let output = command
        .current_dir(root)
        .args([
            "build",
            "--release",
            "--locked",
            "-p",
            "swe-cli",
            "--bin",
            "aw-swe",
        ])
        .output()
        .map_err(|err| format!("could not start the release build: {err}"))?;
    print!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "release build failed (exit {:?}): {}",
            output.status.code(),
            output_text(&output)
        ))
    }
}

pub(crate) fn git_text(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = base_command(Path::new("git"))
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|err| format!("could not start git: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed (exit {:?}): {}",
            args.join(" "),
            output.status.code(),
            output_text(&output)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Compress the staged tree into `zip_path` through the host's
/// .NET zip support via PowerShell, returning the entry names the
/// archive actually received. Tries `powershell` then `pwsh`.
pub(crate) fn create_zip(scratch: &Path, stage: &Path, zip_path: &Path) -> Result<Vec<String>, String> {
    let script_path = scratch.join("pack.ps1");
    fs::write(&script_path, PACK_SCRIPT)
        .map_err(|err| format!("could not write {}: {err}", script_path.display()))?;
    let mut last_spawn_error: Option<io::Error> = None;
    for program in ["powershell.exe", "pwsh.exe", "powershell", "pwsh"] {
        let mut command = Command::new(program);
        command
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&script_path)
            .args(["-StageDir"])
            .arg(stage)
            .args(["-ZipPath"])
            .arg(zip_path)
            .stdin(std::process::Stdio::null());
        match command.output() {
            Ok(output) => {
                if !output.status.success() {
                    return Err(format!(
                        "zip creation through {program} failed (exit {:?}): {}",
                        output.status.code(),
                        output_text(&output)
                    ));
                }
                if !zip_path.is_file() {
                    return Err(format!(
                        "zip creation through {program} produced no file at {}",
                        zip_path.display()
                    ));
                }
                let text = String::from_utf8_lossy(&output.stdout);
                return Ok(text
                    .lines()
                    .filter_map(|line| line.strip_prefix("ENTRY "))
                    .map(|entry| entry.trim().replace('\\', "/"))
                    .collect());
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                last_spawn_error = Some(err);
            }
            Err(err) => {
                return Err(format!("could not start {program} for zip creation: {err}"));
            }
        }
    }
    Err(format!(
        "no PowerShell executable (powershell/pwsh) was found for zip creation: {last_spawn_error:?}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_workspace_package_version_only() {
        let manifest = "[package]\nname = \"x\"\nversion = \"9.9.9\"\n\n\
            [workspace.package]\nversion = \"1.2.3\"\nedition = \"2024\"\n\n\
            [workspace]\nmembers = []\n";
        assert_eq!(parse_workspace_version(manifest).unwrap(), "1.2.3");
        assert!(parse_workspace_version("[workspace]\nversion = \"1.0.0\"\n").is_err());
        validate_version("1.0.0").unwrap();
        assert!(validate_version("../evil").is_err());
        assert!(validate_version("").is_err());
    }

    #[test]
    fn names_the_package_from_the_version() {
        assert_eq!(package_file_name("1.0.0"), "aw-swe-cli-1.0.0.zip");
        assert_eq!(
            package_file_name("1.0.4"),
            "aw-swe-cli-1.0.4.zip"
        );
        assert_eq!(
            sha256_line("abc123", "aw-swe-cli-1.0.0.zip"),
            "abc123  aw-swe-cli-1.0.0.zip\n"
        );
    }

    #[test]
    fn payload_is_flat_executable_plus_docs() {
        assert_eq!(
            PAYLOAD_ENTRIES,
            [
                "aw-swe.exe",
                "README.md",
                "CHANGELOG.md",
                "docs/cli.md",
                "docs/guide.md",
                "docs/development.md",
                "docs/rules.md",
            ]
        );
    }

    #[test]
    fn copies_the_stable_installer_asset_unchanged() {
        let scratch = unique_scratch_root("release-package-stable-shape-test").unwrap();
        let _guard = ScratchGuard::new(scratch.clone());
        let source = scratch.join("install.ps1");
        let destination = scratch.join("output").join("install.ps1");
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::write(&source, b"stable installer bytes").unwrap();
        copy_install_asset(&source, &destination).unwrap();
        assert_eq!(fs::read(destination).unwrap(), b"stable installer bytes");
    }

    #[test]
    fn resolves_the_output_directory() {
        let root = Path::new("repo-root");
        assert_eq!(resolve_output_dir(root, Some("dist")), root.join("dist"));
        assert_eq!(
            resolve_output_dir(root, None),
            root.join("target").join("release-package")
        );
        let absolute = env::temp_dir();
        assert_eq!(
            resolve_output_dir(root, Some(absolute.to_str().unwrap())),
            absolute
        );
    }
}
