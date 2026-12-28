//! Opt-in reference package assembly, independent of stable release payloads.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::release_package;
use crate::release_support::{ScratchGuard, base_command, output_text, unique_scratch_root};

const PACKAGE_VERSION: &str = "2.0.0-alpha.1";
const INPUT_DIRS: [&str; 4] = ["rules", "fixtures", "tools", "plugins/acme-tools"];
const REQUIRED_FILES: [&str; 3] = [
    "BASELINE.md",
    "tools/replay-baseline.ps1",
    "tools/replay-support.ps1",
];

pub fn run(output: Option<String>) -> i32 {
    match run_inner(output) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("release-package --reference: {error}");
            2
        }
    }
}

fn run_inner(output: Option<String>) -> Result<(), String> {
    if !cfg!(windows) || env::consts::ARCH != "x86_64" {
        return Err(format!(
            "reference packaging supports Windows x64 hosts only; this host is {} {}",
            env::consts::OS,
            env::consts::ARCH
        ));
    }

    let root = release_package::workspace_root();
    let source_files = reference_source_files(&root)?;
    let source_commit = release_package::git_text(&root, &["rev-parse", "HEAD"])?;
    validate_commit_oid(&source_commit)?;
    ensure_tracked_source_clean(&root, &source_commit)?;

    let output_dir = release_package::resolve_output_dir(&root, output.as_deref());
    println!(
        "release-package --reference: package version {PACKAGE_VERSION}, source commit {source_commit}"
    );
    println!("release-package --reference: building release binary (locked)...");
    release_package::build_release(&root)?;
    ensure_tracked_source_clean(&root, &source_commit)?;

    let binary = root.join("target").join("release").join("aw-swe.exe");
    if !binary.is_file() {
        return Err(format!(
            "release binary is missing after the build: {}",
            binary.display()
        ));
    }
    let binary_version = binary_version(&binary)?;
    let scratch = unique_scratch_root("reference-package")?;
    let _guard = ScratchGuard::new(scratch.clone());
    let catalog_root = scratch.join("catalog-probe");
    fs::create_dir_all(&catalog_root)
        .map_err(|error| format!("could not create {}: {error}", catalog_root.display()))?;
    let catalog_lock = initialize_catalog(&binary, &catalog_root)?;
    verify_catalog_sources(&root.join("rules"), &catalog_root.join("rules"))?;

    fs::create_dir_all(&output_dir)
        .map_err(|error| format!("could not create {}: {error}", output_dir.display()))?;
    let package = create_package(PackageRequest {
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
        "release-package --reference: wrote {}",
        package.zip_path.display()
    );
    println!(
        "release-package --reference: wrote {}",
        package.sidecar_path.display()
    );
    println!(
        "release-package --reference: sha256 {}  {}",
        package.zip_sha256,
        package
            .zip_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
    );
    println!(
        "release-package --reference: inventory sha256 {}",
        package.inventory_sha256
    );
    println!(
        "release-package --reference: catalog lock sha256 {}",
        package.catalog_lock_sha256
    );
    Ok(())
}

pub(crate) fn ensure_tracked_source_clean(root: &Path, source_commit: &str) -> Result<(), String> {
    let head = release_package::git_text(root, &["rev-parse", "HEAD"])?;
    if head != source_commit {
        return Err(format!(
            "source HEAD changed while packaging: expected {source_commit}, got {head}"
        ));
    }
    let dirty =
        release_package::git_text(root, &["status", "--porcelain", "--untracked-files=no"])?;
    if !dirty.trim().is_empty() {
        let shown: Vec<&str> = dirty.lines().take(20).collect();
        return Err(format!(
            "tracked working tree is dirty at {head}; commit the changes first; reference packaging does not accept --allow-dirty.\n{}",
            shown.join("\n")
        ));
    }
    Ok(())
}

pub(crate) fn validate_commit_oid(commit: &str) -> Result<(), String> {
    if matches!(commit.len(), 40 | 64) && commit.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(format!(
            "git returned an invalid full source commit OID: {commit}"
        ))
    }
}

pub(crate) fn binary_version(binary: &Path) -> Result<String, String> {
    let output = base_command(binary)
        .arg("--version")
        .output()
        .map_err(|error| format!("could not run {} --version: {error}", binary.display()))?;
    if !output.status.success() {
        return Err(format!(
            "packaged binary --version failed (exit {:?}): {}",
            output.status.code(),
            output_text(&output)
        ));
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let version = text
        .strip_prefix("aw-swe ")
        .ok_or_else(|| format!("unexpected binary --version output: {text}"))?;
    release_package::validate_version(version)?;
    Ok(version.to_string())
}

pub(crate) fn initialize_catalog(binary: &Path, root: &Path) -> Result<PathBuf, String> {
    let output = base_command(binary)
        .args(["catalog", "init", "--root"])
        .arg(root)
        .arg("--json")
        .output()
        .map_err(|error| format!("could not run packaged binary catalog init: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "packaged binary catalog init failed (exit {:?}): {}",
            output.status.code(),
            output_text(&output)
        ));
    }
    let lock = root.join("aw-swe.lock");
    if !lock.is_file() {
        return Err("packaged binary catalog init did not produce aw-swe.lock".to_string());
    }
    Ok(lock)
}

pub(crate) fn reference_source_files(root: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    for relative in REQUIRED_FILES {
        let path = root.join(relative);
        if !path.is_file() {
            return Err(format!(
                "required reference input is missing: {}",
                path.display()
            ));
        }
    }

    let mut files = Vec::new();
    for directory in INPUT_DIRS {
        let path = root.join(directory);
        if !path.is_dir() {
            return Err(format!(
                "required reference input directory is missing: {}",
                path.display()
            ));
        }
        collect_tree(root, &path, &mut files)?;
    }
    files.push(("BASELINE.md".to_string(), root.join("BASELINE.md")));
    files.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(files)
}

pub(crate) fn collect_tree(
    root: &Path,
    directory: &Path,
    files: &mut Vec<(String, PathBuf)>,
) -> Result<(), String> {
    let entries = fs::read_dir(directory)
        .map_err(|error| format!("could not read {}: {error}", directory.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("could not read directory entry: {error}"))?;
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|error| format!("could not inspect {}: {error}", path.display()))?;
        if file_type.is_dir() {
            collect_tree(root, &path, files)?;
        } else if file_type.is_file() {
            let relative = path
                .strip_prefix(root)
                .map_err(|error| {
                    format!(
                        "could not make {} workspace-relative: {error}",
                        path.display()
                    )
                })?
                .to_str()
                .ok_or_else(|| format!("reference input path is not UTF-8: {}", path.display()))?
                .replace('\\', "/");
            files.push((relative, path));
        } else {
            return Err(format!(
                "unsupported non-file reference input: {}",
                path.display()
            ));
        }
    }
    Ok(())
}

pub(crate) fn verify_catalog_sources(
    source_rules: &Path,
    embedded_rules: &Path,
) -> Result<(), String> {
    let source = catalog_rule_files(source_rules)?;
    let embedded = catalog_rule_files(embedded_rules)?;
    if source.is_empty() || source != embedded {
        return Err(
            "reference input rules do not match the packaged binary's embedded catalog".to_string(),
        );
    }
    Ok(())
}

fn catalog_rule_files(root: &Path) -> Result<BTreeMap<String, Vec<u8>>, String> {
    if !root.is_dir() {
        return Err(format!(
            "catalog rules directory is missing: {}",
            root.display()
        ));
    }
    let mut files = BTreeMap::new();
    for (relative, path) in tree_paths(root)? {
        if Path::new(&relative)
            .extension()
            .is_some_and(|extension| extension == "toml")
        {
            let bytes = fs::read(&path)
                .map_err(|error| format!("could not read {}: {error}", path.display()))?;
            files.insert(relative, bytes);
        }
    }
    Ok(files)
}

fn tree_paths(root: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let mut files = Vec::new();
    collect_tree(root, root, &mut files)?;
    files.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(files)
}

pub(crate) struct Package {
    pub(crate) zip_path: PathBuf,
    pub(crate) sidecar_path: PathBuf,
    pub(crate) zip_sha256: String,
    pub(crate) inventory_sha256: String,
    pub(crate) catalog_lock_sha256: String,
}

#[derive(Clone)]
struct InventoryEntry {
    path: String,
    sha256: String,
    bytes: u64,
}

impl InventoryEntry {
    fn json(&self) -> serde_json::Value {
        serde_json::json!({ "path": self.path, "sha256": self.sha256, "bytes": self.bytes })
    }
}

pub(crate) struct PackageRequest<'a> {
    pub(crate) source_files: &'a [(String, PathBuf)],
    pub(crate) binary: &'a Path,
    pub(crate) catalog_lock: &'a Path,
    pub(crate) output_dir: &'a Path,
    pub(crate) source_commit: &'a str,
    pub(crate) binary_version: &'a str,
    pub(crate) scratch: &'a Path,
    pub(crate) package_version: &'a str,
}

pub(crate) fn create_package(request: PackageRequest<'_>) -> Result<Package, String> {
    let PackageRequest {
        source_files,
        binary,
        catalog_lock,
        output_dir,
        source_commit,
        binary_version,
        scratch,
        package_version,
    } = request;
    release_package::validate_version(package_version)?;
    release_package::validate_version(binary_version)?;
    validate_commit_oid(source_commit)?;

    let stage = scratch.join("reference-stage");
    fs::create_dir_all(&stage)
        .map_err(|error| format!("could not create {}: {error}", stage.display()))?;
    stage_file(binary, &stage.join("aw-swe.exe"))?;
    for (relative, source) in source_files {
        stage_file(source, &stage.join(relative))?;
    }
    stage_file(catalog_lock, &stage.join("aw-swe.lock"))?;

    let entries = inventory_entries(&stage)?;
    let inventory_sha256 = inventory_digest(&entries);
    let catalog_entries: Vec<InventoryEntry> = entries
        .iter()
        .filter(|entry| entry.path.starts_with("rules/") && entry.path.ends_with(".toml"))
        .cloned()
        .collect();
    let catalog_inventory_sha256 = inventory_digest(&catalog_entries);
    let catalog_lock_sha256 = entries
        .iter()
        .find(|entry| entry.path == "aw-swe.lock")
        .map(|entry| entry.sha256.clone())
        .ok_or_else(|| "reference package is missing generated aw-swe.lock".to_string())?;
    let components: Vec<serde_json::Value> = entries.iter().map(InventoryEntry::json).collect();
    let inventory = serde_json::json!({
        "algorithm": "sha256",
        "digest": inventory_sha256,
        "files": components.clone(),
    });
    let manifest = serde_json::json!({
        "package_version": package_version,
        "binary_version": binary_version,
        "binary_provenance": "source-built",
        "binary_is_released_asset": false,
        "source_commit_oid": source_commit,
        "catalog_inventory_sha256": catalog_inventory_sha256,
        "catalog_inventory_sha256_input": "rules/*.toml inventory rows sorted by path and encoded as path\\0hash\\0bytes\\n",
        "catalog_lock_sha256": catalog_lock_sha256,
        "catalog_lock_sha256_input": "SHA-256 of the complete aw-swe.lock file bytes",
        "inventory_sha256": inventory_sha256,
        "components": components,
    });
    write_json(&stage.join("inventory.json"), &inventory)?;
    write_json(&stage.join("reference-manifest.json"), &manifest)?;

    let zip_name = package_file_name(package_version);
    let zip_path = output_dir.join(&zip_name);
    let actual = release_package::create_zip(scratch, &stage, &zip_path)?;
    let mut expected = tree_paths(&stage)?
        .into_iter()
        .map(|(relative, _)| relative)
        .collect::<Vec<_>>();
    expected.sort();
    let mut actual = actual;
    actual.sort();
    if actual != expected {
        return Err(format!(
            "reference zip entry list mismatch: expected {expected:?}, got {actual:?}"
        ));
    }

    let zip_sha256 = sha256_file(&zip_path)?;
    let sidecar_path = output_dir.join(format!("{zip_name}.sha256"));
    fs::write(
        &sidecar_path,
        release_package::sha256_line(&zip_sha256, &zip_name),
    )
    .map_err(|error| format!("could not write {}: {error}", sidecar_path.display()))?;
    let sidecar = fs::read_to_string(&sidecar_path)
        .map_err(|error| format!("could not read {}: {error}", sidecar_path.display()))?;
    if sidecar != release_package::sha256_line(&sha256_file(&zip_path)?, &zip_name) {
        return Err("reference package SHA-256 sidecar does not match the created ZIP".to_string());
    }

    Ok(Package {
        zip_path,
        sidecar_path,
        zip_sha256,
        inventory_sha256,
        catalog_lock_sha256,
    })
}

fn stage_file(source: &Path, destination: &Path) -> Result<(), String> {
    if !source.is_file() {
        return Err(format!(
            "required reference input is missing: {}",
            source.display()
        ));
    }
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    }
    fs::copy(source, destination).map_err(|error| {
        format!(
            "could not stage {} into {}: {error}",
            source.display(),
            destination.display()
        )
    })?;
    Ok(())
}

fn inventory_entries(root: &Path) -> Result<Vec<InventoryEntry>, String> {
    tree_paths(root)?
        .into_iter()
        .map(|(path, full_path)| {
            let metadata = fs::metadata(&full_path)
                .map_err(|error| format!("could not inspect {}: {error}", full_path.display()))?;
            Ok(InventoryEntry {
                path,
                sha256: sha256_file(&full_path)?,
                bytes: metadata.len(),
            })
        })
        .collect()
}

fn inventory_digest(entries: &[InventoryEntry]) -> String {
    let mut digest = Sha256::new();
    for entry in entries {
        digest.update(entry.path.as_bytes());
        digest.update(b"\0");
        digest.update(entry.sha256.as_bytes());
        digest.update(b"\0");
        digest.update(entry.bytes.to_string().as_bytes());
        digest.update(b"\n");
    }
    format!("{:x}", digest.finalize())
}

fn write_json(path: &Path, value: &serde_json::Value) -> Result<(), String> {
    let mut bytes = serde_json::to_vec_pretty(value)
        .map_err(|error| format!("could not serialize {}: {error}", path.display()))?;
    bytes.push(b'\n');
    fs::write(path, bytes).map_err(|error| format!("could not write {}: {error}", path.display()))
}

fn package_file_name(version: &str) -> String {
    format!("aw-swe-reference-{version}-windows-x64.zip")
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = std::io::Read::read(&mut file, &mut buffer)
            .map_err(|error| format!("could not hash {}: {error}", path.display()))?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    use crate::release_support::ScratchGuard;

    fn fixture_root(scratch: &Path) -> PathBuf {
        let root = scratch.join("input");
        for relative in [
            "rules/RULE.toml",
            "fixtures/baseline-replay/pilot/base.txt",
            "tools/replay-baseline.ps1",
            "tools/replay-support.ps1",
            "tools/ruff.lock",
            "plugins/acme-tools/plugin.toml",
        ] {
            let path = root.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("input for {relative}\n")).unwrap();
        }
        fs::write(root.join("BASELINE.md"), "reference guide\n").unwrap();
        root
    }

    #[test]
    fn release_package_reference_assembles_inventory_and_manifest_without_installer() {
        let scratch = unique_scratch_root("release-package-reference-test").unwrap();
        let _guard = ScratchGuard::new(scratch.clone());
        let root = release_package::workspace_root();
        let source_files = reference_source_files(&root).unwrap();
        let source_commit = release_package::git_text(&root, &["rev-parse", "HEAD"]).unwrap();
        let binary = scratch.join("aw-swe.exe");
        let binary_bytes = b"binary bytes";
        fs::write(&binary, binary_bytes).unwrap();
        let lock = scratch.join("aw-swe.lock");
        fs::write(&lock, "catalog-digest = \"fixture\"\n").unwrap();
        let output = scratch.join("output");
        fs::create_dir_all(&output).unwrap();
        let package = create_package(PackageRequest {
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

        let zip_name = package_file_name(PACKAGE_VERSION);
        assert_eq!(
            package.zip_path.file_name().unwrap(),
            std::ffi::OsStr::new(&zip_name)
        );
        assert_eq!(
            fs::read_to_string(&package.sidecar_path).unwrap(),
            format!("{}  {zip_name}\n", package.zip_sha256)
        );
        assert!(!output.join("install.ps1").exists());
        assert!(!package.inventory_sha256.is_empty());
        assert!(!package.catalog_lock_sha256.is_empty());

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
        let binary_component = manifest["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["path"] == "aw-swe.exe")
            .unwrap();
        assert_eq!(
            binary_component["sha256"],
            format!("{:x}", Sha256::digest(binary_bytes))
        );
        assert_eq!(manifest["inventory_sha256"], package.inventory_sha256);
        assert_eq!(inventory["digest"], package.inventory_sha256);
        assert_eq!(manifest["components"], inventory["files"]);
        assert!(manifest.get("catalog_digest").is_none());
        assert_eq!(
            manifest["catalog_inventory_sha256_input"],
            "rules/*.toml inventory rows sorted by path and encoded as path\\0hash\\0bytes\\n"
        );
        assert_eq!(
            manifest["catalog_lock_sha256_input"],
            "SHA-256 of the complete aw-swe.lock file bytes"
        );

        let mut expected_catalog_inventory = Sha256::new();
        let mut catalog_components: Vec<&serde_json::Value> = inventory["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| {
                let path = entry["path"].as_str().unwrap();
                path.starts_with("rules/") && path.ends_with(".toml")
            })
            .collect();
        catalog_components.sort_by(|left, right| {
            left["path"]
                .as_str()
                .unwrap()
                .cmp(right["path"].as_str().unwrap())
        });
        for entry in catalog_components {
            expected_catalog_inventory.update(entry["path"].as_str().unwrap().as_bytes());
            expected_catalog_inventory.update(b"\0");
            expected_catalog_inventory.update(entry["sha256"].as_str().unwrap().as_bytes());
            expected_catalog_inventory.update(b"\0");
            expected_catalog_inventory
                .update(entry["bytes"].as_u64().unwrap().to_string().as_bytes());
            expected_catalog_inventory.update(b"\n");
        }
        assert_eq!(
            manifest["catalog_inventory_sha256"],
            format!("{:x}", expected_catalog_inventory.finalize())
        );

        let lock_path = extract.join("aw-swe.lock");
        let lock_bytes = fs::read(&lock_path).unwrap();
        assert_eq!(
            manifest["catalog_lock_sha256"],
            format!("{:x}", Sha256::digest(&lock_bytes))
        );
        assert!(!extract.join("install.ps1").exists());
        for entry in inventory["files"].as_array().unwrap() {
            let relative = entry["path"].as_str().unwrap();
            let path = extract.join(relative);
            assert_eq!(sha256_file(&path).unwrap(), entry["sha256"]);
            assert_eq!(
                fs::metadata(path).unwrap().len(),
                entry["bytes"].as_u64().unwrap()
            );
        }
    }

    #[test]
    fn release_package_reference_rejects_missing_replay_input() {
        let scratch = unique_scratch_root("release-package-reference-missing-test").unwrap();
        let _guard = ScratchGuard::new(scratch.clone());
        let root = fixture_root(&scratch);
        fs::remove_file(root.join("tools/replay-support.ps1")).unwrap();
        let error = reference_source_files(&root).unwrap_err();
        assert!(error.contains("required reference input is missing"));
        assert!(error.contains("replay-support.ps1"));
    }

    #[test]
    fn release_package_reference_rejects_catalog_from_another_source() {
        let scratch = unique_scratch_root("release-package-reference-catalog-test").unwrap();
        let _guard = ScratchGuard::new(scratch.clone());
        let source = scratch.join("source-rules");
        let embedded = scratch.join("embedded-rules");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&embedded).unwrap();
        fs::write(source.join("RULE.toml"), "source\n").unwrap();
        fs::write(embedded.join("RULE.toml"), "other source\n").unwrap();
        let error = verify_catalog_sources(&source, &embedded).unwrap_err();
        assert!(error.contains("do not match"));
    }

    fn expand_archive(zip: &Path, destination: &Path) -> Result<(), String> {
        let script_path = destination
            .parent()
            .unwrap()
            .join("extract-test-package.ps1");
        fs::write(
            &script_path,
            r#"param([string]$ZipPath, [string]$Destination)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName 'System.IO.Compression.FileSystem'
[System.IO.Compression.ZipFile]::ExtractToDirectory($ZipPath, $Destination)
"#,
        )
        .map_err(|error| format!("could not write {}: {error}", script_path.display()))?;
        let mut last_error = None;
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
                        output_text(&output)
                    ));
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    last_error = Some(error)
                }
                Err(error) => return Err(format!("could not start {program}: {error}")),
            }
        }
        Err(format!("no PowerShell executable found: {last_error:?}"))
    }
}
