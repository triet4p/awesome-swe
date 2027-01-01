//! Disposable Git fixture and caller-owned tool binding for `aw-swe plan` tests.
//! All scratch lives under the workspace `.tmp` directory; no test mutates
//! process-global environment.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, OnceLock};

use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

pub(crate) const CANARY: &str = "SYNTHETIC-CANARY-DO-NOT-EMIT";

static COUNTER: AtomicU64 = AtomicU64::new(0);
static SPEC_COUNTER: AtomicU64 = AtomicU64::new(0);
static TEST_GUARD: Mutex<()> = Mutex::new(());

pub(crate) struct Fixture {
    pub(crate) scratch: PathBuf,
    pub(crate) root: PathBuf,
    pub(crate) bin: PathBuf,
    pub(crate) tool: PathBuf,
    pub(crate) base: String,
    pub(crate) head: String,
    pub(crate) marker: PathBuf,
    external: FixtureExternal,
    verifiers: BTreeMap<String, Value>,
    caller_input: OnceLock<CallerInput>,
}

pub(crate) struct FixtureExternal {
    pub(crate) contract_path: PathBuf,
    pub(crate) contract_digest: String,
    pub(crate) executable: PathBuf,
    pub(crate) executable_digest: String,
}

pub(crate) struct CallerInput {
    pub(crate) scopes: Vec<Value>,
}

impl Fixture {
    /// Canary markers are shared by the whole fixture, so tests asserting
    /// zero spawn must not run concurrently with execution tests.
    pub(crate) fn guard() -> MutexGuard<'static, ()> {
        TEST_GUARD.lock().unwrap_or_else(|err| err.into_inner())
    }

    pub(crate) fn new() -> Self {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let scratch_parent = workspace.join(".tmp/plan-cli-tests");
        fs::create_dir_all(&scratch_parent).expect("plan scratch parent");
        let scratch = scratch_parent.join(format!(
            "{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&scratch).expect("unique fixture scratch");
        let root = scratch.join("repo");
        let bin = scratch.join("bin");
        fs::create_dir(&root).expect("fixture root");
        fs::create_dir(&bin).expect("canary bin");
        let marker = scratch.join("spawn-marker.txt");
        fs::write(scratch.join("outside-canary.txt"), CANARY).expect("outside canary");

        git(&root, &["init", "--quiet"]);
        git(&root, &["config", "core.autocrlf", "false"]);
        git(&root, &["config", "user.name", "Plan Fixture"]);
        git(
            &root,
            &["config", "user.email", "plan-fixture@example.invalid"],
        );
        git(&root, &["config", "commit.gpgsign", "false"]);

        for relative in [
            ".swe/policy.toml",
            "tools/python-floor.lock",
            "tools/ruff.lock",
        ] {
            let dest = root.join(relative);
            fs::create_dir_all(dest.parent().expect("parent")).expect("parent dir");
            fs::copy(workspace.join(relative), &dest).expect("copy policy or lock");
        }
        // The registered-schema rule requires caller-supplied base targets;
        // exclude it so the execution grant has no unresolved knowledge gaps.
        let catalog_subset = [
            "CFG-002", "DEP-001", "DEP-002", "DEP-004", "HYG-001", "HYG-002", "HYG-004", "SCP-001",
            "SCP-002", "SCP-004", "SUP-001", "SUP-002", "SUP-003", "TST-006",
        ]
        .join(",");
        let init = Command::new(env!("CARGO_BIN_EXE_aw-swe"))
            .args(["catalog", "init", "--root"])
            .arg(&root)
            .args(["--only", &catalog_subset, "--json"])
            .output()
            .expect("catalog init runs");
        assert!(
            init.status.success(),
            "catalog init failed: {}",
            String::from_utf8_lossy(&init.stderr)
        );

        fs::create_dir_all(root.join("src")).expect("src dir");
        fs::write(root.join("src/app.py"), "x = 1\n").expect("python base");
        fs::write(root.join("README.md"), "# base\n").expect("readme base");
        let external_root = PathBuf::from(format!(
            "{}-tools",
            scratch.to_string_lossy().trim_end_matches(['/', '\\'])
        ));
        fs::create_dir_all(&external_root).expect("external tool root");
        let ruff = resolve_ruff();
        let gates = format!(
            "schema = 1\n\n[[gates]]\nid = \"caller-gate\"\nargv = [\"{}\", \"--version\"]\n",
            ruff.to_string_lossy().replace('\\', "\\\\")
        );
        fs::write(root.join("gates.toml"), &gates).expect("base gates manifest");
        let contract_path = external_root.join("gates-contract.toml");
        fs::write(&contract_path, &gates).expect("caller-owned contract copy");
        let external = FixtureExternal {
            contract_digest: sha256_hex(gates.as_bytes()),
            contract_path,
            executable: ruff.clone(),
            executable_digest: sha256_hex(&fs::read(&ruff).expect("ruff bytes")),
        };
        git(&root, &["add", "--all"]);
        git(&root, &["commit", "--quiet", "-m", "base"]);
        let base = git_text(&root, &["rev-parse", "HEAD"]);

        fs::write(
            root.join("src/app.py"),
            format!("# {CANARY}\nimport os  # noqa\n"),
        )
        .expect("python head");
        fs::write(root.join("untracked-canary.txt"), CANARY).expect("untracked canary");
        git(&root, &["add", "--all"]);
        git(&root, &["commit", "--quiet", "-m", "head"]);
        let head = git_text(&root, &["rev-parse", "HEAD"]);

        // Canary-named executables on the child PATH: if plan or an
        // unauthorized execution ever looks up a verifier by PATH, these
        // write the marker file.
        for name in ["ruff.bat", "pyright.bat", "pytest.bat", "aw-swe-runner.bat"] {
            fs::write(
                bin.join(name),
                format!("@echo off\r\necho {CANARY} > \"{}\"\r\n", marker.display()),
            )
            .expect("canary launcher");
        }

        let preview = Command::new(env!("CARGO_BIN_EXE_aw-swe"))
            .args(["preview", "--root"])
            .arg(&root)
            .args(["--base", &base, "--head", &head, "--json"])
            .output()
            .expect("preview runs during fixture setup");
        assert!(
            preview.status.success(),
            "preview setup failed: {}",
            String::from_utf8_lossy(&preview.stderr)
        );
        let preview_data: Value = serde_json::from_slice(&preview.stdout).expect("preview JSON");
        let verifiers: BTreeMap<String, Value> = preview_data["explanation"]["inventory"]
            .as_array()
            .expect("inventory")
            .iter()
            .filter(|row| row["state"] == "selected" && row["blocking"] == true)
            .map(|row| {
                (
                    row["rule_id"].as_str().unwrap_or_default().to_string(),
                    json!({
                        "verifier": row["verifier"],
                        "language": row["language"],
                    }),
                )
            })
            .collect();
        assert!(!verifiers.is_empty(), "expected selected base obligations");

        Self {
            scratch,
            root,
            bin,
            tool: resolve_ruff(),
            base,
            head,
            marker,
            external,
            verifiers,
            caller_input: OnceLock::new(),
        }
    }

    /// Shared read-only fixture for tests that do not mutate the candidate
    /// tree: Git/catalog setup is expensive on Windows, and every invocation
    /// uses its own scratch spec output outside the repository.
    pub(crate) fn shared() -> &'static Self {
        static FIXTURE: LazyLock<Fixture> = LazyLock::new(Fixture::new);
        &FIXTURE
    }

    pub(crate) fn spec_path(&self) -> PathBuf {
        self.scratch.join(format!(
            "caller-runner-{}-{}.json",
            std::process::id(),
            SPEC_COUNTER.fetch_add(1, Ordering::Relaxed)
        ))
    }

    pub(crate) fn write_spec(&self, value: Value) -> PathBuf {
        let path = self.spec_path();
        fs::write(
            &path,
            serde_json::to_string_pretty(&value).expect("spec JSON"),
        )
        .expect("write runner spec");
        path
    }

    pub(crate) fn spec_json(&self, boundary: &str) -> Value {
        let mut spec = self.spec_json_for(boundary);
        if boundary == "handoff" {
            spec["batch"] = json!({ "dirty_paths": ["src/app.py"] });
        }
        spec
    }

    pub(crate) fn caller_input(&self) -> &CallerInput {
        self.caller_input.get_or_init(|| {
            let mut bound = self.bound_args();
            bound.push("--json".to_string());
            let output = self.run_plan(&bound.iter().map(String::as_str).collect::<Vec<_>>());
            assert!(
                output.status.success(),
                "plan ledger setup failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let plan: Value = serde_json::from_slice(&output.stdout).expect("plan JSON");
            let obligations = plan["plan"]["obligations"].as_array().expect("obligations");
            let indices: BTreeMap<&str, usize> = obligations
                .iter()
                .enumerate()
                .filter_map(|(index, row)| Some((row["obligation_id"].as_str()?, index)))
                .collect();
            let mut needed = BTreeMap::<usize, String>::new();
            for action in plan["plan"]["actions"].as_array().expect("actions") {
                if action["required"] != true || action["lane"] == "skip" {
                    continue;
                }
                for id in action["obligation_ids"].as_array().expect("obligation_ids") {
                    if let Some(index) = indices.get(id.as_str().unwrap_or_default()) {
                        needed.insert(*index, action["tool"].as_str().unwrap_or("").to_string());
                    }
                }
            }
            assert!(!needed.is_empty(), "expected required planned actions");
            let scopes = needed
                .iter()
                .map(|(index, tool)| {
                    let raw_rule = obligations[*index]["rule_id"].as_str().unwrap_or_default();
                    let rule_id = if raw_rule == "unspecified" {
                        ""
                    } else {
                        raw_rule
                    };
                    let meta = self.verifiers.get(raw_rule);
                    let verifier = meta
                        .and_then(|v| v["verifier"].as_str())
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            let derived = tool.strip_prefix("native:").unwrap_or(tool);
                            if derived.is_empty() {
                                "caller:domain".to_string()
                            } else {
                                derived.to_string()
                            }
                        });
                    let language = meta
                        .and_then(|v| v["language"].as_str())
                        .unwrap_or("python");
                    json!({
                        "obligation_index": index,
                        "rule_id": rule_id,
                        "verifier": verifier,
                        "tool_version": "0.11.13",
                        "granularity": "file_local",
                        "language": language,
                        "roots": [],
                        "narrowing_proof": "unproven",
                        "consumer_coverage_proof": "unproven",
                        "widening": "none",
                        "targets": ["src/app.py"]
                    })
                })
                .collect();
            CallerInput { scopes }
        })
    }

    pub(crate) fn external_spec_json(&self, boundary: &str, external_permission: bool) -> Value {
        let mut spec = self.spec_json(boundary);
        spec["permissions"]["external"] = json!(external_permission);
        spec["external"] = json!({
            "contracts": [{
                "name": "caller-gate",
                "kind": "declared_gate",
                "revision": self.base,
                "digest": self.external.contract_digest,
                "contract_path": self.external.contract_path.to_string_lossy(),
                "argv": [
                    self.external.executable.to_string_lossy(),
                    "--version"
                ],
                "applies": ["src/app.py"],
                "declared_rules": ["CFG-002"],
                "delegate": "host_bound_trusted",
                "timeout_millis": 60000,
                "output_cap_bytes": 262144
            }],
            "permitted": [{
                "name": "caller-gate",
                "kind": "declared_gate",
                "executable": self.external.executable.to_string_lossy(),
                "digest": self.external.contract_digest,
                "executable_digest": self.external.executable_digest,
                "base_oid": self.base
            }]
        });
        spec
    }

    pub(crate) fn spec_json_for(&self, boundary: &str) -> Value {
        let caller = self.caller_input();
        json!({
            "schema": "aw-swe-plan-runner/1",
            "boundary": boundary,
            "base": self.base,
            "head": self.head,
            "runner": {
                "executable": self.tool.to_string_lossy(),
                "version": "0.11.13"
            },
            "permissions": {
                "native": true,
                "external": false,
                "model": false
            },
            "scopes": caller.scopes,
            "scratch": self.scratch.to_string_lossy()
        })
    }

    pub(crate) fn run_plan(&self, args: &[&str]) -> Output {
        self.plan_command(args)
            .output()
            .expect("aw-swe plan starts")
    }

    pub(crate) fn plan_command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aw-swe"));
        command
            .args(["plan", "--root"])
            .arg(&self.root)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let existing_path = std::env::var_os("PATH").unwrap_or_default();
        let mut path = std::ffi::OsString::from(self.bin.as_os_str());
        path.push(";");
        path.push(existing_path);
        command.env("PATH", path);
        command
    }

    pub(crate) fn bound_args(&self) -> Vec<String> {
        vec![
            "--base".to_string(),
            self.base.clone(),
            "--head".to_string(),
            self.head.clone(),
            "--boundary".to_string(),
            "deadline".to_string(),
        ]
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(&mut text, "{byte:02x}").expect("hex write");
    }
    text
}

fn resolve_ruff() -> PathBuf {
    let name = if cfg!(windows) { "ruff.exe" } else { "ruff" };
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return std::fs::canonicalize(candidate).expect("canonical ruff path");
        }
    }
    panic!("caller-owned Ruff 0.11.13 executable not found on PATH");
}

fn git(dir: &Path, args: &[&str]) {
    let output = git_output(dir, args);
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn git_text(dir: &Path, args: &[&str]) -> String {
    String::from_utf8(git_output(dir, args).stdout)
        .expect("git UTF-8")
        .trim()
        .to_string()
}

fn git_output(dir: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git starts")
}
