//! Opt-in OMP observer package assembly, independent of stable and alpha.1 packages.

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::reference_package;
use crate::release_package;
use crate::release_support::{ScratchGuard, unique_scratch_root};

const PACKAGE_VERSION: &str = "2.0.0-alpha.3";
const EXTRA_DIRECTORIES: [&str; 2] = ["integrations/omp", "integrations/git"];
const EXTRA_FILES: [&str; 2] = ["README.md", "CHANGELOG.md"];

pub fn run(output: Option<String>) -> i32 {
    match run_inner(output) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("release-package --omp-reference: {error}");
            2
        }
    }
}

fn run_inner(output: Option<String>) -> Result<(), String> {
    if !cfg!(windows) || env::consts::ARCH != "x86_64" {
        return Err(format!(
            "OMP reference packaging supports Windows x64 hosts only; this host is {} {}",
            env::consts::OS,
            env::consts::ARCH
        ));
    }

    let root = release_package::workspace_root();
    let source_files = omp_reference_source_files(&root)?;
    let source_commit = release_package::git_text(&root, &["rev-parse", "HEAD"])?;
    reference_package::validate_commit_oid(&source_commit)?;
    reference_package::ensure_tracked_source_clean(&root, &source_commit)?;

    let output_dir = release_package::resolve_output_dir(&root, output.as_deref());
    ensure_no_installer_asset(&output_dir)?;
    println!(
        "release-package --omp-reference: package version {PACKAGE_VERSION}, source commit {source_commit}"
    );
    println!("release-package --omp-reference: building release binary (locked)...");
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
    let scratch = unique_scratch_root("omp-reference-package")?;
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
        "release-package --omp-reference: wrote {}",
        package.zip_path.display()
    );
    println!(
        "release-package --omp-reference: wrote {}",
        package.sidecar_path.display()
    );
    println!(
        "release-package --omp-reference: sha256 {}  {}",
        package.zip_sha256,
        package
            .zip_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
    );
    println!(
        "release-package --omp-reference: inventory sha256 {}",
        package.inventory_sha256
    );
    println!(
        "release-package --omp-reference: catalog lock sha256 {}",
        package.catalog_lock_sha256
    );
    Ok(())
}

fn ensure_no_installer_asset(output_dir: &Path) -> Result<(), String> {
    if output_dir.join("install.ps1").exists() {
        return Err(format!(
            "output directory already contains install.ps1; choose a dedicated OMP pilot directory: {}",
            output_dir.display()
        ));
    }
    Ok(())
}

fn omp_reference_source_files(root: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let mut files = reference_package::reference_source_files(root)?;
    for relative in EXTRA_FILES {
        let path = root.join(relative);
        if !path.is_file() {
            return Err(format!(
                "required OMP reference input is missing: {}",
                path.display()
            ));
        }
        files.push((relative.to_string(), path));
    }
    for relative in EXTRA_DIRECTORIES {
        let path = root.join(relative);
        if !path.is_dir() {
            return Err(format!(
                "required OMP reference input directory is missing: {}",
                path.display()
            ));
        }
        reference_package::collect_tree(root, &path, &mut files)?;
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
    fn omp_reference_package_rejects_an_existing_installer_without_removing_it() {
        let scratch = unique_scratch_root("omp-reference-installer-test").unwrap();
        let _guard = ScratchGuard::new(scratch.clone());
        let output = scratch.join("output");
        fs::create_dir_all(&output).unwrap();
        let installer = output.join("install.ps1");
        fs::write(&installer, "caller-owned installer\\n").unwrap();

        let error = ensure_no_installer_asset(&output).unwrap_err();
        assert!(error.contains("dedicated OMP pilot directory"));
        assert_eq!(
            fs::read_to_string(installer).unwrap(),
            "caller-owned installer\\n"
        );
    }

    #[test]
    fn omp_reference_package_inventory_selects_observer_git_consumer_and_guides() {
        let root = release_package::workspace_root();
        let files = omp_reference_source_files(&root).unwrap();
        let paths: Vec<&str> = files
            .iter()
            .map(|(relative, _)| relative.as_str())
            .collect();
        for required in [
            "README.md",
            "CHANGELOG.md",
            "integrations/omp/index.ts",
            "integrations/omp/observer.ts",
            "integrations/omp/README.md",
            "integrations/git/post-commit",
            "integrations/git/consume.ps1",
            "integrations/git/README.md",
        ] {
            assert!(
                paths.contains(&required),
                "missing package input {required}"
            );
        }
        assert!(!paths.contains(&"install.ps1"));
        assert!(!paths.iter().any(|path| path.starts_with(".tmp/")));
    }

    #[test]
    fn omp_reference_package_manifest_and_zip_match_the_selected_inventory() {
        let scratch = unique_scratch_root("omp-reference-package-test").unwrap();
        let _guard = ScratchGuard::new(scratch.clone());
        let root = release_package::workspace_root();
        let source_files = omp_reference_source_files(&root).unwrap();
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
        assert_eq!(inventory["digest"], package.inventory_sha256);
        assert_eq!(manifest["components"], inventory["files"]);
        assert!(!extract.join("install.ps1").exists());

        let entries = inventory["files"].as_array().unwrap();
        for required in [
            "aw-swe.exe",
            "integrations/omp/index.ts",
            "integrations/git/post-commit",
            "integrations/git/consume.ps1",
        ] {
            assert!(entries.iter().any(|entry| entry["path"] == required));
        }
        for entry in entries {
            let relative = entry["path"].as_str().unwrap();
            let path = extract.join(relative);
            let bytes = fs::read(&path).unwrap();
            assert_eq!(format!("{:x}", Sha256::digest(&bytes)), entry["sha256"]);
            assert_eq!(bytes.len() as u64, entry["bytes"].as_u64().unwrap());
        }
    }

    #[test]
    fn omp_reference_package_excludes_untracked_and_ignored_sources_but_keeps_generated_inputs() {
        let scratch = unique_scratch_root("omp-reference-provenance-test").unwrap();
        let _guard = ScratchGuard::new(scratch.clone());
        let root = scratch.join("source");
        fs::create_dir_all(root.join("integrations/omp")).unwrap();
        fs::create_dir_all(root.join("integrations/git")).unwrap();
        fs::write(
            root.join(".gitignore"),
            "/target/\nintegrations/git/ignored.ps1\n",
        )
        .unwrap();
        fs::write(root.join("integrations/omp/tracked.ts"), "tracked\n").unwrap();
        fs::write(root.join("integrations/omp/untracked.ts"), "untracked\n").unwrap();
        fs::write(root.join("integrations/git/ignored.ps1"), "ignored\n").unwrap();

        run_git(&root, &["init"]);
        run_git(
            &root,
            &["add", "--", ".gitignore", "integrations/omp/tracked.ts"],
        );
        run_git(
            &root,
            &[
                "-c",
                "user.name=OMP package test",
                "-c",
                "user.email=omp-package-test@example.invalid",
                "commit",
                "-m",
                "tracked package source",
            ],
        );
        run_git(
            &root,
            &["check-ignore", "--quiet", "integrations/git/ignored.ps1"],
        );

        let mut source_files = vec![
            (
                "integrations/omp/tracked.ts".to_string(),
                root.join("integrations/omp/tracked.ts"),
            ),
            (
                "integrations/omp/untracked.ts".to_string(),
                root.join("integrations/omp/untracked.ts"),
            ),
            (
                "integrations/git/ignored.ps1".to_string(),
                root.join("integrations/git/ignored.ps1"),
            ),
        ];
        retain_tracked_source_files(&root, &mut source_files).unwrap();
        assert_eq!(
            source_files
                .iter()
                .map(|(relative, _)| relative.as_str())
                .collect::<Vec<_>>(),
            ["integrations/omp/tracked.ts"]
        );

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
        assert!(component_paths.contains(&"integrations/omp/tracked.ts"));
        assert!(component_paths.contains(&"aw-swe.exe"));
        assert!(component_paths.contains(&"aw-swe.lock"));
        assert!(!component_paths.contains(&"integrations/omp/untracked.ts"));
        assert!(!component_paths.contains(&"integrations/git/ignored.ps1"));
        assert!(!extract.join("integrations/omp/untracked.ts").exists());
        assert!(!extract.join("integrations/git/ignored.ps1").exists());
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
            .join("extract-omp-reference-test.ps1");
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
