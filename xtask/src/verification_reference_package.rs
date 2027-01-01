//! Opt-in verification reference package assembly, independent of stable and earlier reference packages.

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::reference_package;
use crate::release_package;
use crate::release_support::{ScratchGuard, unique_scratch_root};

const PACKAGE_VERSION: &str = "2.0.0-alpha.6";
const VERIFICATION_SOURCE_FILES: [&str; 25] = [
    "docs/cli.md",
    "docs/guide.md",
    "fixtures/planner/README.md",
    "fixtures/planner/base/.swe/policy.toml",
    "fixtures/planner/base/README.md",
    "fixtures/planner/base/docs/diagrams/arch.mmd",
    "fixtures/planner/base/pyrightconfig.json",
    "fixtures/planner/base/src/app.py",
    "fixtures/planner/base/src/consumer.py",
    "fixtures/planner/base/src/provider.py",
    "fixtures/planner/base/tools/ruff.lock",
    "fixtures/planner/matrix.json",
    "fixtures/planner/replay-compare.ps1",
    "fixtures/planner/replay-lib.ps1",
    "fixtures/planner/replay-verification-barrier.ps1",
    "fixtures/planner/replay-verification.ps1",
    "fixtures/planner/replay.ps1",
    "fixtures/planner/runner-profile.example.json",
    "fixtures/planner/tools/gate-probe.ps1",
    "fixtures/planner/tools/ruff-barrier.cs",
    "fixtures/planner/tools/sentinel-child.ps1",
    "fixtures/planner/tools/verification-fault.ps1",
    "schema/plan-v1.schema.json",
    "schema/plan-verification-v1.schema.json",
    "skills/aw-swe-schema/references/plan-report.md",
];

pub fn run(output: Option<String>) -> i32 {
    match run_inner(output) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("release-package --verification-reference: {error}");
            2
        }
    }
}

fn run_inner(output: Option<String>) -> Result<(), String> {
    if !cfg!(windows) || env::consts::ARCH != "x86_64" {
        return Err(format!(
            "verification reference packaging supports Windows x64 hosts only; this host is {} {}",
            env::consts::OS,
            env::consts::ARCH
        ));
    }

    let root = release_package::workspace_root();
    let source_files = verification_reference_source_files(&root)?;
    let source_commit = release_package::git_text(&root, &["rev-parse", "HEAD"])?;
    reference_package::validate_commit_oid(&source_commit)?;
    reference_package::ensure_tracked_source_clean(&root, &source_commit)?;

    let output_dir = release_package::resolve_output_dir(&root, output.as_deref());
    ensure_no_installer_asset(&output_dir)?;
    println!(
        "release-package --verification-reference: package version {PACKAGE_VERSION}, source commit {source_commit}"
    );
    println!("release-package --verification-reference: building release binary (locked)...");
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
    let scratch = unique_scratch_root("verification-reference-package")?;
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
        "release-package --verification-reference: wrote {}",
        package.zip_path.display()
    );
    println!(
        "release-package --verification-reference: wrote {}",
        package.sidecar_path.display()
    );
    println!(
        "release-package --verification-reference: sha256 {}  {}",
        package.zip_sha256,
        package
            .zip_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
    );
    println!(
        "release-package --verification-reference: inventory sha256 {}",
        package.inventory_sha256
    );
    println!(
        "release-package --verification-reference: catalog lock sha256 {}",
        package.catalog_lock_sha256
    );
    Ok(())
}

fn ensure_no_installer_asset(output_dir: &Path) -> Result<(), String> {
    if output_dir.join("install.ps1").exists() {
        return Err(format!(
            "output directory already contains install.ps1; choose a dedicated verification reference directory: {}",
            output_dir.display()
        ));
    }
    Ok(())
}

fn verification_reference_source_files(root: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let mut files = Vec::new();
    for relative in VERIFICATION_SOURCE_FILES {
        let path = root.join(relative);
        if !path.is_file() {
            return Err(format!(
                "required verification reference input is missing: {}",
                path.display()
            ));
        }
        files.push((relative.to_string(), path));
    }
    retain_tracked_source_files(root, &mut files)?;
    files.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(files)
}

fn retain_tracked_source_files(root: &Path, files: &mut [(String, PathBuf)]) -> Result<(), String> {
    let tracked = release_package::git_text(root, &["ls-files", "--cached", "-z"])?;
    let tracked_paths: HashSet<&str> = tracked
        .split(char::from(0))
        .filter(|relative| !relative.is_empty())
        .collect();
    let untracked: Vec<&str> = files
        .iter()
        .map(|(relative, _)| relative.as_str())
        .filter(|relative| !tracked_paths.contains(relative))
        .collect();
    if !untracked.is_empty() {
        return Err(format!(
            "verification reference inputs are not tracked: {}",
            untracked.join(", ")
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::process::Command;

    fn expand_archive(zip: &Path, destination: &Path) -> Result<(), String> {
        let script = destination
            .parent()
            .unwrap_or(destination)
            .join("expand-verification-archive.ps1");
        fs::write(
            &script,
            format!(
                "param($ZipPath, $Destination)\n$ErrorActionPreference = 'Stop'\nAdd-Type -AssemblyName 'System.IO.Compression.FileSystem'\n[System.IO.Compression.ZipFile]::ExtractToDirectory('{}', '{}')\n",
                zip.display().to_string().replace('\'', "''"),
                destination.display().to_string().replace('\'', "''")
            ),
        )
        .map_err(|error| format!("could not write extraction helper: {error}"))?;
        let output = Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&script)
            .output()
            .map_err(|error| format!("could not start powershell: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "archive extraction failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(())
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

    fn build_package(
        scratch: &Path,
        source_files: &[(String, PathBuf)],
        source_commit: &str,
        binary: &Path,
        lock: &Path,
    ) -> reference_package::Package {
        let output = scratch.join("output");
        fs::create_dir_all(&output).unwrap();
        reference_package::create_package(reference_package::PackageRequest {
            source_files,
            binary,
            catalog_lock: lock,
            output_dir: &output,
            source_commit,
            binary_version: "1.0.4",
            scratch,
            package_version: PACKAGE_VERSION,
        })
        .unwrap()
    }

    #[test]
    fn verification_reference_package_rejects_an_existing_installer_without_removing_it() {
        let scratch = unique_scratch_root("verification-reference-installer-test").unwrap();
        let _guard = ScratchGuard::new(scratch.clone());
        let output = scratch.join("output");
        fs::create_dir_all(&output).unwrap();
        let installer = output.join("install.ps1");
        fs::write(&installer, "caller-owned installer\n").unwrap();

        let error = ensure_no_installer_asset(&output).unwrap_err();
        assert!(error.contains("dedicated verification reference directory"));
        assert_eq!(
            fs::read_to_string(installer).unwrap(),
            "caller-owned installer\n"
        );
    }

    #[test]
    fn verification_reference_package_selects_only_the_tracked_verification_whitelist() {
        let root = release_package::workspace_root();
        let files = verification_reference_source_files(&root).unwrap();
        let paths: Vec<&str> = files
            .iter()
            .map(|(relative, _)| relative.as_str())
            .collect();
        assert_eq!(paths, VERIFICATION_SOURCE_FILES);

        for required in [
            "schema/plan-verification-v1.schema.json",
            "schema/plan-v1.schema.json",
            "docs/guide.md",
            "docs/cli.md",
            "fixtures/planner/README.md",
            "fixtures/planner/matrix.json",
            "fixtures/planner/replay.ps1",
            "fixtures/planner/replay-verification.ps1",
            "fixtures/planner/replay-verification-barrier.ps1",
            "fixtures/planner/tools/ruff-barrier.cs",
            "fixtures/planner/tools/verification-fault.ps1",
        ] {
            assert!(
                paths.contains(&required),
                "missing verification package input {required}"
            );
        }

        for excluded in [
            "install.ps1",
            ".swe/policy.toml",
            "README.md",
            "BASELINE.md",
            "CHANGELOG.md",
            "Cargo.toml",
            "xtask/src/main.rs",
            "docs/development.md",
            "rules/DEP-001.toml",
            "schema/preview-v1.schema.json",
            "tools/replay-baseline.ps1",
            "fixtures/baseline-replay/pre-catalog/base/sample.py",
            "fixtures/planner/verification-state/cache.db",
            "fixtures/planner/canary-untracked.ps1",
        ] {
            assert!(
                !paths.contains(&excluded),
                "unexpected verification package input {excluded}"
            );
        }
        assert!(!paths.iter().any(|path| path.starts_with(".tmp/")));
        assert!(!paths.iter().any(|path| path.starts_with("target/")));
        assert!(!paths.iter().any(|path| path.starts_with("artifacts/")));
        assert!(!paths.iter().any(|path| path.starts_with(".swe/")));
        assert!(!paths.iter().any(|path| path.starts_with("rules/")));
        assert!(!paths.iter().any(|path| path.ends_with(".db")));
        assert!(!paths.iter().any(|path| path.contains("verification-state")));
    }

    #[test]
    fn verification_reference_package_manifest_and_zip_match_the_selected_inventory() {
        let scratch = unique_scratch_root("verification-reference-package-test").unwrap();
        let _guard = ScratchGuard::new(scratch.clone());
        let root = release_package::workspace_root();
        let source_files = verification_reference_source_files(&root).unwrap();
        let source_commit = release_package::git_text(&root, &["rev-parse", "HEAD"]).unwrap();
        let binary = scratch.join("aw-swe.exe");
        let binary_bytes = b"fixture binary bytes";
        fs::write(&binary, binary_bytes).unwrap();
        let lock = scratch.join("aw-swe.lock");
        fs::write(&lock, "catalog-digest = \"fixture\"\n").unwrap();
        let package = build_package(&scratch, &source_files, &source_commit, &binary, &lock);

        let zip_name = "aw-swe-reference-2.0.0-alpha.6-windows-x64.zip";
        assert_eq!(
            package.zip_path.file_name().unwrap(),
            std::ffi::OsStr::new(zip_name)
        );
        assert_eq!(
            fs::read_to_string(&package.sidecar_path).unwrap(),
            format!("{}  {zip_name}\n", package.zip_sha256)
        );
        assert!(
            !package
                .zip_path
                .parent()
                .unwrap()
                .join("install.ps1")
                .exists()
        );

        let extract = scratch.join("extract");
        fs::create_dir_all(&extract).unwrap();
        expand_archive(&package.zip_path, &extract).unwrap();
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(extract.join("reference-manifest.json")).unwrap())
                .unwrap();
        let inventory: serde_json::Value =
            serde_json::from_slice(&fs::read(extract.join("inventory.json")).unwrap()).unwrap();
        assert_eq!(PACKAGE_VERSION, "2.0.0-alpha.6");
        assert_eq!(manifest["package_version"], "2.0.0-alpha.6");
        assert_eq!(manifest["binary_version"], "1.0.4");
        assert_eq!(manifest["binary_provenance"], "source-built");
        assert_eq!(manifest["binary_is_released_asset"], false);
        assert_eq!(manifest["source_commit_oid"], source_commit);
        assert_eq!(manifest["inventory_sha256"], package.inventory_sha256);
        assert_eq!(manifest["catalog_lock_sha256"], package.catalog_lock_sha256);
        assert_eq!(inventory["digest"], package.inventory_sha256);
        assert_eq!(manifest["components"], inventory["files"]);

        let entries = inventory["files"].as_array().unwrap();
        assert_eq!(entries.len(), VERIFICATION_SOURCE_FILES.len() + 2);
        let mut payload_paths: Vec<&str> = entries
            .iter()
            .map(|entry| entry["path"].as_str().unwrap())
            .filter(|path| *path != "aw-swe.exe" && *path != "aw-swe.lock")
            .collect();
        payload_paths.sort_unstable();
        let mut expected_paths: Vec<&str> = VERIFICATION_SOURCE_FILES.to_vec();
        expected_paths.sort_unstable();
        assert_eq!(payload_paths, expected_paths);
        for required in [
            "aw-swe.exe",
            "aw-swe.lock",
            "schema/plan-verification-v1.schema.json",
            "schema/plan-v1.schema.json",
            "docs/guide.md",
            "docs/cli.md",
            "skills/aw-swe-schema/references/plan-report.md",
            "fixtures/planner/README.md",
            "fixtures/planner/matrix.json",
            "fixtures/planner/replay.ps1",
            "fixtures/planner/replay-verification.ps1",
            "fixtures/planner/replay-verification-barrier.ps1",
            "fixtures/planner/tools/ruff-barrier.cs",
            "fixtures/planner/tools/verification-fault.ps1",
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
                    && !candidate.starts_with("rules/")
                    && candidate != Path::new("install.ps1")
                    && !relative.ends_with(".db")
                    && !relative.contains("verification-state"),
                "unexpected payload entry {relative}"
            );
        }
        assert!(!extract.join("install.ps1").exists());
        assert!(!extract.join("schema/preview-v1.schema.json").exists());
        assert!(!extract.join("fixtures/planner/verification-state").exists());
    }

    #[test]
    fn verification_reference_package_excludes_untracked_ignored_and_unlisted_inputs() {
        let scratch = unique_scratch_root("verification-reference-provenance-test").unwrap();
        let _guard = ScratchGuard::new(scratch.clone());
        let root = scratch.join("source");
        for relative in VERIFICATION_SOURCE_FILES {
            let path = root.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, format!("tracked verification input {relative}\n")).unwrap();
        }
        let forbidden = [
            ".swe/policy.toml",
            "install.ps1",
            ".tmp/verification-reference/evidence.json",
            "fixtures/planner/.tmp/evidence.json",
            "fixtures/planner/verification-state/cache.db",
            "fixtures/planner/unlisted.ps1",
            "fixtures/planner/ignored.ps1",
            "fixtures/planner/canary-untracked.ps1",
            "fixtures/planner/base/secrets.env",
            "target/release/extra.exe",
            "artifacts/verification/report.json",
        ];
        for relative in forbidden {
            let path = root.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "forbidden payload\n").unwrap();
        }
        fs::write(
            root.join(".gitignore"),
            "/target/\nartifacts/\nfixtures/planner/ignored.ps1\n",
        )
        .unwrap();

        run_git(&root, &["init"]);
        let mut add_args = vec!["add", "--", ".gitignore"];
        let add_refs: Vec<&str> = VERIFICATION_SOURCE_FILES.to_vec();
        add_args.extend(add_refs);
        run_git(&root, &add_args);
        run_git(
            &root,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "-m",
                "tracked verification inputs",
            ],
        );
        run_git(
            &root,
            &["check-ignore", "--quiet", "fixtures/planner/ignored.ps1"],
        );

        let source_files = verification_reference_source_files(&root).unwrap();
        assert_eq!(
            source_files
                .iter()
                .map(|(relative, _)| relative.as_str())
                .collect::<Vec<_>>(),
            VERIFICATION_SOURCE_FILES
        );
        let source_commit = release_package::git_text(&root, &["rev-parse", "HEAD"]).unwrap();
        let binary = scratch.join("aw-swe.exe");
        fs::write(&binary, b"generated release binary").unwrap();
        let lock = scratch.join("aw-swe.lock");
        fs::write(&lock, "generated catalog lock\n").unwrap();
        let package = build_package(&scratch, &source_files, &source_commit, &binary, &lock);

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
        assert_eq!(component_paths.len(), VERIFICATION_SOURCE_FILES.len() + 2);
        assert!(component_paths.contains(&"aw-swe.exe"));
        assert!(component_paths.contains(&"aw-swe.lock"));
        for relative in VERIFICATION_SOURCE_FILES {
            assert!(component_paths.contains(&relative));
        }
        for excluded in forbidden {
            assert!(
                !component_paths.contains(&excluded),
                "unexpected component {excluded}"
            );
            assert!(!extract.join(excluded).exists());
        }
    }

    #[test]
    fn verification_reference_package_rejects_untracked_whitelist_inputs() {
        let scratch = unique_scratch_root("verification-reference-untracked-test").unwrap();
        let _guard = ScratchGuard::new(scratch.clone());
        let root = scratch.join("source");
        for relative in VERIFICATION_SOURCE_FILES {
            let path = root.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "untracked\n").unwrap();
        }
        run_git(&root, &["init"]);
        let error = verification_reference_source_files(&root).unwrap_err();
        assert!(error.contains("are not tracked"));
    }

    #[test]
    fn verification_reference_package_requires_the_opt_in_verification_harness() {
        let scratch = unique_scratch_root("verification-reference-harness-test").unwrap();
        let _guard = ScratchGuard::new(scratch.clone());
        let root = scratch.join("source");
        for relative in VERIFICATION_SOURCE_FILES {
            let path = root.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "fixture\n").unwrap();
        }
        fs::remove_file(root.join("fixtures/planner/replay-verification.ps1")).unwrap();
        let error = verification_reference_source_files(&root).unwrap_err();
        assert!(error.contains("required verification reference input is missing"));
        assert!(error.contains("replay-verification.ps1"));
    }
}
