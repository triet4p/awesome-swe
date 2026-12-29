//! Opt-in discovery reference package assembly, independent of stable and earlier reference packages.

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::reference_package;
use crate::release_package;
use crate::release_support::{ScratchGuard, unique_scratch_root};

const PACKAGE_VERSION: &str = "2.0.0-alpha.4";
const DISCOVERY_FILES: [&str; 4] = [
    "README.md",
    "docs/guide.md",
    "schema/preview-v1.schema.json",
    "skills/aw-swe-schema/references/preview-report.md",
];

pub fn run(output: Option<String>) -> i32 {
    match run_inner(output) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("release-package --discovery-reference: {error}");
            2
        }
    }
}

fn run_inner(output: Option<String>) -> Result<(), String> {
    if !cfg!(windows) || env::consts::ARCH != "x86_64" {
        return Err(format!(
            "discovery reference packaging supports Windows x64 hosts only; this host is {} {}",
            env::consts::OS,
            env::consts::ARCH
        ));
    }

    let root = release_package::workspace_root();
    let source_files = discovery_reference_source_files(&root)?;
    let source_commit = release_package::git_text(&root, &["rev-parse", "HEAD"])?;
    reference_package::validate_commit_oid(&source_commit)?;
    reference_package::ensure_tracked_source_clean(&root, &source_commit)?;

    let output_dir = release_package::resolve_output_dir(&root, output.as_deref());
    ensure_no_installer_asset(&output_dir)?;
    println!(
        "release-package --discovery-reference: package version {PACKAGE_VERSION}, source commit {source_commit}"
    );
    println!("release-package --discovery-reference: building release binary (locked)...");
    release_package::build_release(&root)?;
    reference_package::ensure_tracked_source_clean(&root, &source_commit)?;

    let binary = root.join("target").join("release").join("aw-swe.exe");
    if !binary.is_file() {
        return Err(format!(
            "release binary is missing after the build: {}",
            binary.display()
        ));
    }
    let binary_version = reference_package::binary_version(&binary)?;
    let scratch = unique_scratch_root("discovery-reference-package")?;
    let _guard = ScratchGuard::new(scratch.clone());
    let catalog_root = scratch.join("catalog-probe");
    fs::create_dir_all(&catalog_root)
        .map_err(|error| format!("could not create {}: {error}", catalog_root.display()))?;
    let catalog_lock = reference_package::initialize_catalog(&binary, &catalog_root)?;
    reference_package::verify_catalog_sources(&root.join("rules"), &catalog_root.join("rules"))?;

    fs::create_dir_all(&output_dir)
        .map_err(|error| format!("could not create {}: {error}", output_dir.display()))?;
    let package = reference_package::create_package(reference_package::PackageRequest {
        source_files: &source_files,
        binary: &binary,
        catalog_lock: &catalog_lock,
        output_dir: &output_dir,
        source_commit: &source_commit,
        binary_version: &binary_version,
        scratch: &scratch,
        package_version: PACKAGE_VERSION,
    })?;
    println!(
        "release-package --discovery-reference: wrote {}",
        package.zip_path.display()
    );
    println!(
        "release-package --discovery-reference: wrote {}",
        package.sidecar_path.display()
    );
    println!(
        "release-package --discovery-reference: sha256 {}  {}",
        package.zip_sha256,
        package
            .zip_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
    );
    println!(
        "release-package --discovery-reference: inventory sha256 {}",
        package.inventory_sha256
    );
    println!(
        "release-package --discovery-reference: catalog lock sha256 {}",
        package.catalog_lock_sha256
    );
    Ok(())
}

fn ensure_no_installer_asset(output_dir: &Path) -> Result<(), String> {
    if output_dir.join("install.ps1").exists() {
        return Err(format!(
            "output directory already contains install.ps1; choose a dedicated discovery reference directory: {}",
            output_dir.display()
        ));
    }
    Ok(())
}

fn discovery_reference_source_files(root: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let mut files = reference_package::reference_source_files(root)?;
    for relative in DISCOVERY_FILES {
        let path = root.join(relative);
        if !path.is_file() {
            return Err(format!(
                "required discovery reference input is missing: {}",
                path.display()
            ));
        }
        files.push((relative.to_string(), path));
    }
    files.sort_by(|left, right| left.0.cmp(&right.0));
    retain_tracked_source_files(root, &mut files)?;
    Ok(files)
}

fn retain_tracked_source_files(
    root: &Path,
    files: &mut Vec<(String, PathBuf)>,
) -> Result<(), String> {
    let tracked = release_package::git_text(root, &["ls-files", "--cached", "-z"])?;
    let tracked_paths: HashSet<&str> = tracked
        .split(char::from(0))
        .filter(|relative| !relative.is_empty())
        .collect();
    files.retain(|(relative, _)| tracked_paths.contains(relative.as_str()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::process::{Command, Stdio};

    #[test]
    fn discovery_reference_package_rejects_an_existing_installer_without_removing_it() {
        let scratch = unique_scratch_root("discovery-reference-installer-test").unwrap();
        let _guard = ScratchGuard::new(scratch.clone());
        let output = scratch.join("output");
        fs::create_dir_all(&output).unwrap();
        let installer = output.join("install.ps1");
        fs::write(&installer, "caller-owned installer\n").unwrap();

        let error = ensure_no_installer_asset(&output).unwrap_err();
        assert!(error.contains("dedicated discovery reference directory"));
        assert_eq!(
            fs::read_to_string(installer).unwrap(),
            "caller-owned installer\n"
        );
    }

    #[test]
    fn discovery_reference_package_selects_only_the_tracked_discovery_whitelist() {
        let root = release_package::workspace_root();
        let files = discovery_reference_source_files(&root).unwrap();
        let paths: Vec<&str> = files
            .iter()
            .map(|(relative, _)| relative.as_str())
            .collect();
        for required in [
            "README.md",
            "BASELINE.md",
            "docs/guide.md",
            "schema/preview-v1.schema.json",
            "skills/aw-swe-schema/references/preview-report.md",
            "rules/DEP-001.toml",
            "tools/replay-baseline.ps1",
            "fixtures/baseline-replay/pre-catalog/base/sample.py",
            "plugins/acme-tools/plugin.toml",
        ] {
            assert!(
                paths.contains(&required),
                "missing discovery package input {required}"
            );
        }
        for excluded in [
            "install.ps1",
            ".swe/policy.toml",
            "xtask/src/main.rs",
            "integrations/omp/observer.ts",
            "CHANGELOG.md",
            "Cargo.toml",
        ] {
            assert!(
                !paths.contains(&excluded),
                "unexpected discovery package input {excluded}"
            );
        }
        assert!(!paths.iter().any(|path| path.starts_with(".tmp/")));
        assert!(!paths.iter().any(|path| path.starts_with("target/")));
        assert!(!paths.iter().any(|path| path.starts_with("artifacts/")));
    }

    #[test]
    fn discovery_reference_package_manifest_and_zip_match_the_selected_inventory() {
        let scratch = unique_scratch_root("discovery-reference-package-test").unwrap();
        let _guard = ScratchGuard::new(scratch.clone());
        let root = release_package::workspace_root();
        let source_files = discovery_reference_source_files(&root).unwrap();
        let source_commit = release_package::git_text(&root, &["rev-parse", "HEAD"]).unwrap();
        let binary = scratch.join("aw-swe.exe");
        let binary_bytes = b"fixture binary bytes";
        fs::write(&binary, binary_bytes).unwrap();
        let lock = scratch.join("aw-swe.lock");
        fs::write(&lock, "catalog-digest = \"fixture\"\n").unwrap();
        let output = scratch.join("output");
        fs::create_dir_all(&output).unwrap();
        let package = reference_package::create_package(reference_package::PackageRequest {
            source_files: &source_files,
            binary: &binary,
            catalog_lock: &lock,
            output_dir: &output,
            source_commit: &source_commit,
            binary_version: "1.0.4",
            scratch: &scratch,
            package_version: PACKAGE_VERSION,
        })
        .unwrap();

        let zip_name = format!("aw-swe-reference-{PACKAGE_VERSION}-windows-x64.zip");
        assert_eq!(
            package.zip_path.file_name().unwrap(),
            std::ffi::OsStr::new(&zip_name)
        );
        assert_eq!(
            fs::read_to_string(&package.sidecar_path).unwrap(),
            format!("{}  {zip_name}\n", package.zip_sha256)
        );
        assert!(!output.join("install.ps1").exists());

        let extract = scratch.join("extract");
        fs::create_dir_all(&extract).unwrap();
        expand_archive(&package.zip_path, &extract).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(extract.join("reference-manifest.json")).unwrap())
                .unwrap();
        let inventory: serde_json::Value =
            serde_json::from_slice(&fs::read(extract.join("inventory.json")).unwrap()).unwrap();
        assert_eq!(manifest["package_version"], PACKAGE_VERSION);
        assert_eq!(manifest["binary_version"], "1.0.4");
        assert_eq!(manifest["binary_provenance"], "source-built");
        assert_eq!(manifest["binary_is_released_asset"], false);
        assert_eq!(manifest["source_commit_oid"], source_commit);
        assert_eq!(manifest["inventory_sha256"], package.inventory_sha256);
        assert_eq!(manifest["catalog_lock_sha256"], package.catalog_lock_sha256);
        assert_eq!(inventory["digest"], package.inventory_sha256);
        assert_eq!(manifest["components"], inventory["files"]);
        assert!(!extract.join("install.ps1").exists());
        assert!(!extract.join(".swe/policy.toml").exists());

        let entries = inventory["files"].as_array().unwrap();
        for required in [
            "aw-swe.exe",
            "aw-swe.lock",
            "schema/preview-v1.schema.json",
            "docs/guide.md",
            "skills/aw-swe-schema/references/preview-report.md",
            "rules/DEP-001.toml",
            "tools/replay-baseline.ps1",
            "fixtures/baseline-replay/pre-catalog/base/sample.py",
        ] {
            assert!(
                entries.iter().any(|entry| entry["path"] == required),
                "missing inventory row {required}"
            );
        }
        let binary_row = entries
            .iter()
            .find(|entry| entry["path"] == "aw-swe.exe")
            .unwrap();
        assert_eq!(
            binary_row["sha256"],
            format!("{:x}", Sha256::digest(binary_bytes))
        );
        for entry in entries {
            let relative = entry["path"].as_str().unwrap();
            let bytes = fs::read(extract.join(relative)).unwrap();
            assert_eq!(format!("{:x}", Sha256::digest(&bytes)), entry["sha256"]);
            assert_eq!(bytes.len() as u64, entry["bytes"].as_u64().unwrap());
            let candidate = Path::new(relative);
            assert!(
                !candidate.starts_with(".tmp/")
                    && !candidate.starts_with(".swe/")
                    && !candidate.starts_with("target/")
                    && !candidate.starts_with("artifacts/")
                    && candidate != Path::new("install.ps1"),
                "unexpected payload entry {relative}"
            );
        }
    }

    #[test]
    fn discovery_reference_package_excludes_untracked_ignored_and_unlisted_inputs() {
        let scratch = unique_scratch_root("discovery-reference-provenance-test").unwrap();
        let _guard = ScratchGuard::new(scratch.clone());
        let root = scratch.join("source");
        fs::create_dir_all(root.join("rules")).unwrap();
        fs::create_dir_all(root.join("schema")).unwrap();
        fs::create_dir_all(root.join(".swe")).unwrap();
        fs::create_dir_all(root.join("fixtures")).unwrap();
        fs::write(root.join(".gitignore"), "/target/\nfixtures/ignored.py\n").unwrap();
        fs::write(root.join("rules/DEP-001.toml"), "tracked rule\n").unwrap();
        fs::write(root.join("schema/preview-v1.schema.json"), "{}\n").unwrap();
        fs::write(root.join("fixtures/tracked.py"), "tracked fixture\n").unwrap();
        fs::write(root.join("fixtures/ignored.py"), "ignored fixture\n").unwrap();
        fs::write(root.join("fixtures/untracked.py"), "untracked fixture\n").unwrap();
        fs::write(root.join(".swe/policy.toml"), "daily config\n").unwrap();
        fs::write(root.join("install.ps1"), "installer\n").unwrap();

        run_git(&root, &["init"]);
        run_git(
            &root,
            &[
                "add",
                "--",
                ".gitignore",
                "rules/DEP-001.toml",
                "schema/preview-v1.schema.json",
                "fixtures/tracked.py",
                ".swe/policy.toml",
                "install.ps1",
            ],
        );
        run_git(
            &root,
            &[
                "-c",
                "user.name=Discovery package test",
                "-c",
                "user.email=discovery-package-test@example.invalid",
                "commit",
                "-m",
                "tracked discovery package source",
            ],
        );

        let mut source_files = vec![
            (
                "rules/DEP-001.toml".to_string(),
                root.join("rules/DEP-001.toml"),
            ),
            (
                "schema/preview-v1.schema.json".to_string(),
                root.join("schema/preview-v1.schema.json"),
            ),
            (
                "fixtures/tracked.py".to_string(),
                root.join("fixtures/tracked.py"),
            ),
            (
                "fixtures/untracked.py".to_string(),
                root.join("fixtures/untracked.py"),
            ),
            (
                "fixtures/ignored.py".to_string(),
                root.join("fixtures/ignored.py"),
            ),
            (
                ".swe/policy.toml".to_string(),
                root.join(".swe/policy.toml"),
            ),
            ("install.ps1".to_string(), root.join("install.ps1")),
        ];
        retain_tracked_source_files(&root, &mut source_files).unwrap();
        assert_eq!(
            source_files
                .iter()
                .map(|(relative, _)| relative.as_str())
                .collect::<Vec<_>>(),
            [
                "rules/DEP-001.toml",
                "schema/preview-v1.schema.json",
                "fixtures/tracked.py",
                ".swe/policy.toml",
                "install.ps1"
            ]
        );
        let source_files: Vec<(String, PathBuf)> = source_files
            .into_iter()
            .filter(|(relative, _)| !relative.starts_with(".swe/") && relative != "install.ps1")
            .collect();

        let source_commit = release_package::git_text(&root, &["rev-parse", "HEAD"]).unwrap();
        let binary = root.join("target/release/aw-swe.exe");
        fs::create_dir_all(binary.parent().unwrap()).unwrap();
        fs::write(&binary, b"generated release binary").unwrap();
        let lock = scratch.join("generated/aw-swe.lock");
        fs::create_dir_all(lock.parent().unwrap()).unwrap();
        fs::write(&lock, "generated catalog lock\n").unwrap();
        let output = scratch.join("output");
        fs::create_dir_all(&output).unwrap();
        let package = reference_package::create_package(reference_package::PackageRequest {
            source_files: &source_files,
            binary: &binary,
            catalog_lock: &lock,
            output_dir: &output,
            source_commit: &source_commit,
            binary_version: "1.0.4",
            scratch: &scratch,
            package_version: PACKAGE_VERSION,
        })
        .unwrap();

        let extract = scratch.join("extract");
        fs::create_dir_all(&extract).unwrap();
        expand_archive(&package.zip_path, &extract).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(extract.join("reference-manifest.json")).unwrap())
                .unwrap();
        let component_paths: Vec<&str> = manifest["components"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["path"].as_str().unwrap())
            .collect();
        assert_eq!(manifest["source_commit_oid"], source_commit);
        assert!(component_paths.contains(&"aw-swe.exe"));
        assert!(component_paths.contains(&"aw-swe.lock"));
        assert!(component_paths.contains(&"rules/DEP-001.toml"));
        assert!(component_paths.contains(&"schema/preview-v1.schema.json"));
        assert!(component_paths.contains(&"fixtures/tracked.py"));
        for excluded in [
            "fixtures/untracked.py",
            "fixtures/ignored.py",
            ".swe/policy.toml",
            "install.ps1",
        ] {
            assert!(
                !component_paths.contains(&excluded),
                "unexpected component {excluded}"
            );
            assert!(!extract.join(excluded).exists());
        }
    }

    fn run_git(root: &Path, arguments: &[&str]) {
        let output = Command::new("git")
            .current_dir(root)
            .args(arguments)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {} failed: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn expand_archive(zip: &Path, destination: &Path) -> Result<(), String> {
        let script_path = destination
            .parent()
            .unwrap()
            .join("extract-discovery-reference-test.ps1");
        fs::write(
            &script_path,
            r#"param([string]$ZipPath, [string]$Destination)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName 'System.IO.Compression.FileSystem'
[System.IO.Compression.ZipFile]::ExtractToDirectory($ZipPath, $Destination)
"#,
        )
        .map_err(|error| format!("could not write {}: {error}", script_path.display()))?;
        for program in ["powershell.exe", "pwsh.exe", "powershell", "pwsh"] {
            match Command::new(program)
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&script_path)
                .arg(zip)
                .arg(destination)
                .stdin(Stdio::null())
                .output()
            {
                Ok(output) if output.status.success() => return Ok(()),
                Ok(output) => {
                    return Err(format!(
                        "could not extract test ZIP through {program}: {}",
                        String::from_utf8_lossy(&output.stderr)
                    ));
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(format!("could not start {program}: {error}")),
            }
        }
        Err("no PowerShell executable found".to_string())
    }
}
