//! Headless consumer contract for `aw-swe preview`: real binary,
//! versioned report, text/JSON agreement, read-only boundary, and
//! schema validation over positive and malformed examples.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use swe_report::preview::{self, ValidationError};

static FIXTURE_COUNTER: AtomicU64 = AtomicU64::new(0);
const CANARY: &str = "SYNTHETIC-CANARY-DO-NOT-EMIT";

#[derive(Debug, Clone, Copy)]
enum FixtureKind {
    New,
    Locked,
    Mixed,
}

struct Fixture {
    scratch: PathBuf,
    root: PathBuf,
}

impl Fixture {
    fn new(kind: FixtureKind) -> Self {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let scratch_parent = workspace.join("target/preview-endpoint-tests");
        fs::create_dir_all(&scratch_parent).expect("preview fixture scratch parent");
        let scratch = scratch_parent.join(format!(
            "{}-{}",
            std::process::id(),
            FIXTURE_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&scratch).expect("unique fixture scratch directory");
        let root = scratch.join("repo");
        fs::create_dir(&root).expect("fixture repository directory");
        fs::write(scratch.join("outside-canary.txt"), CANARY).expect("outside canary");
        git(&root, &["init", "--quiet"]);
        git(&root, &["config", "core.autocrlf", "false"]);
        git(&root, &["config", "user.name", "Preview Fixture"]);
        git(
            &root,
            &["config", "user.email", "preview-fixture@example.invalid"],
        );
        git(&root, &["config", "commit.gpgsign", "false"]);
        fs::write(root.join("untracked-canary.txt"), CANARY).expect("untracked canary");

        let fixture = Self { scratch, root };
        match kind {
            FixtureKind::New => fixture.build_new(),
            FixtureKind::Locked => fixture.build_locked(&workspace),
            FixtureKind::Mixed => fixture.build_mixed(),
        }
        fixture
    }

    fn build_new(&self) {
        fs::write(self.root.join("README.md"), "# new repository\n").expect("readme");
        self.commit("base");
        fs::create_dir_all(self.root.join("src")).expect("src directory");
        fs::write(
            self.root.join("src/app.py"),
            format!("# {CANARY}\nprint('hello')\n"),
        )
        .expect("python target");
        self.commit("head");
    }

    fn build_locked(&self, workspace: &Path) {
        for relative in [
            ".swe/policy.toml",
            "tools/python-floor.lock",
            "tools/ruff.lock",
        ] {
            let dest = self.root.join(relative);
            fs::create_dir_all(dest.parent().expect("parent directory")).expect("parent");
            fs::copy(workspace.join(relative), &dest).expect("copy policy or lock");
        }
        let output = Command::new(env!("CARGO_BIN_EXE_aw-swe"))
            .args(["catalog", "init", "--root"])
            .arg(&self.root)
            .args(["--json"])
            .output()
            .expect("catalog init runs");
        assert!(
            output.status.success(),
            "catalog init setup failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        fs::create_dir_all(self.root.join("src")).expect("src directory");
        fs::write(self.root.join("src/app.py"), "x = 1\n").expect("python base");
        self.commit("base");
        fs::write(
            self.root.join("src/app.py"),
            format!("# {CANARY}\nimport os  # noqa\n"),
        )
        .expect("python head");
        self.commit("head");
    }

    fn build_mixed(&self) {
        fs::create_dir_all(self.root.join("services/api/nested")).expect("nested python package");
        fs::create_dir_all(self.root.join("services/web")).expect("javascript package");
        fs::create_dir_all(self.root.join("crates/core")).expect("cargo package");
        fs::create_dir_all(self.root.join("docs")).expect("docs directory");
        fs::write(
            self.root.join("Cargo.toml"),
            "[package]\nname = \"core\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .expect("Cargo.toml");
        fs::write(
            self.root.join("pyproject.toml"),
            "[project]\nname = \"api\"\nversion = \"0.1.0\"\n",
        )
        .expect("pyproject.toml");
        fs::write(
            self.root.join("services/api/nested/pyproject.toml"),
            "[project]\nname = \"nested\"\nversion = \"0.1.0\"\n",
        )
        .expect("nested pyproject.toml");
        fs::write(
            self.root.join("services/web/package.json"),
            "{\"name\":\"web\",\"version\":\"1.0.0\"}\n",
        )
        .expect("package.json");
        fs::write(self.root.join("crates/core/main.rs"), "fn main() {}\n").expect("rust source");
        fs::write(self.root.join("docs/README.md"), "# base\n").expect("docs base");
        self.commit("base");
        fs::write(self.root.join("docs/README.md"), "# docs update\n").expect("docs head");
        fs::write(
            self.root.join("services/api/run.py"),
            format!("# {CANARY}\nprint('ok')\n"),
        )
        .expect("python head");
        self.commit("head");
    }

    fn commit(&self, message: &str) {
        git(&self.root, &["add", "--all"]);
        git(&self.root, &["commit", "--quiet", "-m", message]);
    }

    fn git(&self, args: &[&str]) -> String {
        git_text(&self.root, args)
    }

    fn run(&self, args: &[&str]) -> Output {
        run_preview(&self.root, args)
    }
}

fn git(dir: &Path, args: &[&str]) {
    assert_git(dir, args);
}

fn git_text(dir: &Path, args: &[&str]) -> String {
    String::from_utf8(assert_git(dir, args).stdout)
        .expect("git output UTF-8")
        .trim()
        .to_string()
}

fn assert_git(dir: &Path, args: &[&str]) -> Output {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git starts");
    assert!(output.status.success(), "git {args:?} failed");
    output
}

fn run_preview(root: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_aw-swe"));
    command
        .args(["preview", "--root"])
        .arg(root)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command.output().expect("aw-swe preview starts")
}

fn stdout_text(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("preview stdout UTF-8")
}

fn stderr_text(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("preview stderr UTF-8")
}

fn assert_no_canary(output: &Output, record: Option<&str>) {
    for (label, text) in [
        ("stdout", stdout_text(output)),
        ("stderr", stderr_text(output)),
    ] {
        assert!(!text.contains(CANARY), "canary leaked to {label}: {text}");
    }
    if let Some(record) = record {
        assert!(
            !record.contains(CANARY),
            "canary leaked to record: {record}"
        );
    }
}

fn schema() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/preview-v1.schema.json");
    serde_json::from_str(&fs::read_to_string(path).expect("preview schema bytes"))
        .expect("valid preview schema JSON")
}

fn matches_pattern(value: &str, pattern: &str) -> bool {
    match pattern {
        "^[a-z0-9][a-z0-9._-]{0,63}$" => {
            let bytes = value.as_bytes();
            let valid = |b: &u8| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
            };
            !bytes.is_empty()
                && bytes.len() <= 64
                && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
                && bytes[1..].iter().all(valid)
        }
        "^([0-9a-f]{40}|[0-9a-f]{64})$" => {
            (value.len() == 40 || value.len() == 64)
                && value
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        }
        other => panic!("unhandled schema pattern `{other}`"),
    }
}

/// Draft 7 integer semantics with the schema's `0..=u64::MAX` bound.
fn schema_integer(value: &Value) -> Option<u64> {
    if let Some(exact) = value.as_u64() {
        return Some(exact);
    }
    let number = value.as_f64()?;
    (number.is_finite()
        && number >= 0.0
        && number < 18446744073709551616.0
        && number.fract() == 0.0
        && ((number as u64) as f64) == number)
        .then_some(number as u64)
}

fn schema_valid(value: &Value, node: &Value, root: &Value) -> bool {
    if let Some(reference) = node.get("$ref").and_then(Value::as_str) {
        let Some(target) = root.pointer(reference.trim_start_matches('#')) else {
            return false;
        };
        return schema_valid(value, target, root);
    }
    if let Some(branches) = node.get("oneOf").and_then(Value::as_array) {
        return branches
            .iter()
            .filter(|branch| schema_valid(value, branch, root))
            .count()
            == 1;
    }
    if let Some(kind) = node.get("type").and_then(Value::as_str) {
        let fits = match kind {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "integer" => schema_integer(value).is_some(),
            "boolean" => value.is_boolean(),
            "null" => value.is_null(),
            other => panic!("unhandled schema type `{other}`"),
        };
        if !fits {
            return false;
        }
    }
    if let Some(expected) = node.get("const") {
        if value != expected {
            return false;
        }
    }
    if let Some(allowed) = node.get("enum").and_then(Value::as_array) {
        if !allowed.contains(value) {
            return false;
        }
    }
    if let Some(minimum) = node.get("minimum").and_then(Value::as_u64) {
        if schema_integer(value).is_none_or(|number| number < minimum) {
            return false;
        }
    }
    if let Some(maximum) = node.get("maximum").and_then(Value::as_u64) {
        if schema_integer(value).is_none_or(|number| number > maximum) {
            return false;
        }
    }
    if let Some(min_length) = node.get("minLength").and_then(Value::as_u64) {
        if !value
            .as_str()
            .is_some_and(|text| text.len() as u64 >= min_length)
        {
            return false;
        }
    }
    if let Some(max_properties) = node.get("maxProperties").and_then(Value::as_u64) {
        if !value
            .as_object()
            .is_some_and(|object| object.len() as u64 <= max_properties)
        {
            return false;
        }
    }
    if let Some(pattern) = node.get("pattern").and_then(Value::as_str) {
        if !value
            .as_str()
            .is_some_and(|text| matches_pattern(text, pattern))
        {
            return false;
        }
    }
    if let Some(required) = node.get("required").and_then(Value::as_array) {
        let Some(object) = value.as_object() else {
            return false;
        };
        for key in required {
            if !object.contains_key(key.as_str().expect("required key string")) {
                return false;
            }
        }
    }
    if let Some(object) = value.as_object() {
        let properties = node.get("properties").and_then(Value::as_object);
        for (key, child) in object {
            if let Some(definition) = properties.and_then(|props| props.get(key)) {
                if !schema_valid(child, definition, root) {
                    return false;
                }
            } else if let Some(additional) = node.get("additionalProperties") {
                match additional {
                    Value::Bool(false) => return false,
                    Value::Bool(true) => {}
                    definition => {
                        if !schema_valid(child, definition, root) {
                            return false;
                        }
                    }
                }
            }
        }
        if let Some(names) = node.get("propertyNames") {
            if let Some(pattern) = names.get("pattern").and_then(Value::as_str) {
                for key in object.keys() {
                    if !matches_pattern(key, pattern) {
                        return false;
                    }
                }
            }
        }
    }
    if let (Some(items), Some(array)) = (node.get("items"), value.as_array()) {
        for item in array {
            if !schema_valid(item, items, root) {
                return false;
            }
        }
    }
    true
}

fn example(name: &str) -> (String, Value) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/preview_examples")
        .join(name);
    let text = fs::read_to_string(&path).expect("example bytes");
    let value: Value = serde_json::from_str(&text).expect("example is JSON");
    (text, value)
}

fn state_in_text(state: &str) -> String {
    state.replace('_', "-")
}

fn join_or_none(items: &[String]) -> String {
    if items.is_empty() {
        "none".to_string()
    } else {
        items.join(", ")
    }
}

fn assert_text_matches_json(text: &str, report: &Value) {
    let explanation = &report["explanation"];
    let schema = report["schema"].as_str().expect("schema string");
    assert!(
        text.lines()
            .next()
            .is_some_and(|line| line == format!("schema: {schema}")),
        "text must carry the same schema version: {text}"
    );
    assert!(
        text.contains(&format!("mode: {}", explanation["mode"].as_str().unwrap())),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "facts: {}",
            state_in_text(explanation["grounding"].as_str().unwrap())
        )),
        "{text}"
    );
    for (json_key, label) in [("base_oid", "base"), ("head_oid", "head")] {
        if let Some(oid) = explanation[json_key].as_str() {
            assert!(text.contains(&format!("{label}: {oid}")), "{text}");
        }
    }
    for key in "changed_paths python_targets protected_proposals profile_proposals \
mixed_packages undetermined conflicts rejected_proposals limits"
        .split_whitespace()
    {
        let items: Vec<String> = explanation[key]
            .as_array()
            .expect("string array")
            .iter()
            .map(|item| item.as_str().expect("string").to_string())
            .collect();
        assert!(
            text.lines()
                .any(|line| line == format!("{key}: {}", join_or_none(&items))),
            "text missing {key}: {text}"
        );
    }
    assert!(
        text.contains(&format!(
            "grants_protected_gate: {}",
            explanation["grants_protected_gate"]
        )),
        "{text}"
    );
    for row in explanation["inventory"].as_array().expect("inventory") {
        let line = format!(
            "  {} v{} status={} role={} language={} state={} blocking={} owner={} verifier={}",
            row["rule_id"].as_str().unwrap(),
            row["version"],
            row["status"].as_str().unwrap(),
            row["logical_role"].as_str().unwrap(),
            row["language"].as_str().unwrap(),
            state_in_text(row["state"].as_str().unwrap()),
            row["blocking"],
            row["owner"].as_str().unwrap(),
            row["verifier"].as_str().unwrap()
        );
        assert!(
            text.lines().any(|actual| actual.starts_with(&line)),
            "{text}"
        );
        for reason in row["reasons"].as_array().expect("reasons") {
            assert!(
                text.lines()
                    .any(|actual| actual == format!("    reason: {}", reason.as_str().unwrap())),
                "text missing reason: {text}"
            );
        }
    }
    for axis in explanation["planned_axes"].as_array().expect("axes") {
        let line = format!(
            "  {}:{} state={} requested={} gaps={} verifier={}",
            axis["language"].as_str().unwrap(),
            axis["rule_id"].as_str().unwrap(),
            state_in_text(axis["state"].as_str().unwrap()),
            join_or_none(
                &axis["requested"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect::<Vec<_>>()
            ),
            join_or_none(
                &axis["gaps"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect::<Vec<_>>()
            ),
            axis["verifier"].as_str().unwrap()
        );
        assert!(text.lines().any(|actual| actual == line), "{text}");
    }
    assert!(!text.contains("verdict:"), "{text}");
}

fn assert_valid_report(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "preview failed: {}",
        stderr_text(output)
    );
    let stdout = stdout_text(output);
    assert_no_canary(output, Some(&stdout));
    let report: Value = serde_json::from_str(stdout.trim()).expect("one JSON report on stdout");
    let schema = schema();
    assert!(
        schema_valid(&report, &schema, &schema),
        "CLI report violates schema/preview-v1.schema.json: {report}"
    );
    let validated = preview::validate_v1(stdout.trim()).expect("CLI report validates as v1");
    assert_eq!(validated.schema, preview::SCHEMA);
    assert!(!validated.explanation.grants_protected_gate);
    assert!(!stdout.contains("\"verdict\""), "{stdout}");
    assert!(
        !stderr_text(output).contains("verdict:"),
        "{}",
        stderr_text(output)
    );
    report
}

fn assert_exit_two(output: &Output) {
    assert_eq!(output.status.code(), Some(2), "expected exit 2");
    assert!(stdout_text(output).is_empty(), "no report on stdout");
    assert!(
        !stderr_text(output).trim().is_empty(),
        "diagnostic on stderr"
    );
    assert_no_canary(output, None);
}

#[test]
fn f_new_local_and_base_head_emit_consistent_text_and_json() {
    let fixture = Fixture::new(FixtureKind::New);
    let refs = fixture.git(&["show-ref"]);
    let status = fixture.git(&["status", "--porcelain"]);

    let local_json = fixture.run(&["--json"]);
    let local = assert_valid_report(&local_json);
    assert_eq!(local["schema"], "aw-swe-preview/1");
    assert_eq!(local["explanation"]["mode"], "local");
    assert_eq!(local["explanation"]["grounding"], "missing_data");
    assert_eq!(local["explanation"]["grants_protected_gate"], false);
    assert_eq!(local["explanation"]["base_oid"], Value::Null);
    assert_eq!(local["explanation"]["head_oid"], Value::Null);
    let local_text_output = fixture.run(&[]);
    assert_no_canary(&local_text_output, None);
    let local_text = stdout_text(&local_text_output);
    assert_text_matches_json(&local_text, &local);

    let base = fixture.git(&["rev-parse", "HEAD~1"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let pair_json = fixture.run(&["--base", &base, "--head", &head, "--json"]);
    let pair = assert_valid_report(&pair_json);
    assert_eq!(pair["explanation"]["mode"], "base_head");
    assert_eq!(pair["explanation"]["grounding"], "real_empty");
    assert_eq!(pair["explanation"]["base_oid"], base);
    assert_eq!(pair["explanation"]["head_oid"], head);
    assert_eq!(pair["explanation"]["changed_paths"], json!(["src/app.py"]));
    assert_eq!(pair["explanation"]["python_targets"], json!(["src/app.py"]));
    let base_head_text = stdout_text(&fixture.run(&["--base", &base, "--head", &head]));
    assert_text_matches_json(&base_head_text, &pair);

    assert_eq!(fixture.git(&["show-ref"]), refs);
    assert_eq!(fixture.git(&["status", "--porcelain"]), status);
}

#[test]
fn f_locked_reports_full_inventory_and_authority_without_verdict_claims() {
    let fixture = Fixture::new(FixtureKind::Locked);
    let base = fixture.git(&["rev-parse", "HEAD~1"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let output = fixture.run(&["--base", &base, "--head", &head, "--json"]);
    let report = assert_valid_report(&output);
    let explanation = &report["explanation"];
    assert_eq!(explanation["mode"], "base_head");
    assert_eq!(explanation["grounding"], "real_empty");
    assert_eq!(explanation["changed_paths"], json!(["src/app.py"]));
    assert_eq!(explanation["conflicts"], json!([]));
    let inventory = explanation["inventory"].as_array().expect("inventory");
    assert_eq!(inventory.len(), 15);
    let by_id = |id: &str| -> &Value {
        inventory
            .iter()
            .find(|row| row["rule_id"] == id)
            .expect("rule in inventory")
    };
    assert_eq!(by_id("SUP-001")["state"], "selected");
    assert_eq!(by_id("SUP-001")["blocking"], true);
    assert_eq!(by_id("DOC-005")["state"], "skipped_not_applicable");
    assert_eq!(by_id("DOC-005")["blocking"], false);

    let text = stdout_text(&fixture.run(&["--base", &base, "--head", &head]));
    assert_text_matches_json(&text, &report);
}

#[test]
fn f_mixed_lists_packages_and_keeps_canary_out_of_all_channels() {
    let fixture = Fixture::new(FixtureKind::Mixed);
    let base = fixture.git(&["rev-parse", "HEAD~1"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let output = fixture.run(&["--base", &base, "--head", &head, "--json"]);
    let report = assert_valid_report(&output);
    let explanation = &report["explanation"];
    assert_eq!(
        explanation["changed_paths"],
        json!(["docs/README.md", "services/api/run.py"])
    );
    assert_eq!(
        explanation["python_targets"],
        json!(["services/api/run.py"])
    );
    let packages: Vec<&str> = explanation["mixed_packages"]
        .as_array()
        .expect("mixed packages")
        .iter()
        .map(|item| item.as_str().unwrap())
        .collect();
    assert!(
        packages.iter().any(|item| item.contains("(Python)")),
        "{packages:?}"
    );
    assert!(
        packages.iter().any(|item| item.contains("(Cargo)")),
        "{packages:?}"
    );
    assert!(
        packages.iter().any(|item| item.contains("(JavaScript)")),
        "{packages:?}"
    );
    let text = stdout_text(&fixture.run(&["--base", &base, "--head", &head]));
    assert_text_matches_json(&text, &report);
    assert!(!text.contains(CANARY), "{text}");
}

#[test]
fn invalid_pair_refs_and_root_exit_two_without_a_report() {
    let fixture = Fixture::new(FixtureKind::New);
    let base = fixture.git(&["rev-parse", "HEAD~1"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let fake_oid = "f".repeat(40);

    assert_exit_two(&fixture.run(&["--head", &head]));
    assert_exit_two(&fixture.run(&["--base", &base]));
    assert_exit_two(&fixture.run(&["--base", "main", "--head", &head]));
    assert_exit_two(&fixture.run(&["--base", &base, "--head", "HEAD"]));
    assert_exit_two(&fixture.run(&["--base", &base[..12], "--head", &head]));
    assert_exit_two(&fixture.run(&["--base", &base, "--head", &fake_oid]));
    assert_exit_two(&fixture.run(&["--base", CANARY, "--head", &head]));
    assert_exit_two(&run_preview(&fixture.scratch.join("missing-root"), &[]));
    assert_exit_two(&run_preview(&fixture.scratch.join(CANARY), &[]));
}

#[test]
fn positive_and_malformed_examples_follow_schema_and_version_contract() {
    let schema = schema();
    // Validator checks raw number lexemes; Python/Draft7 uses lossy f64
    // for integer-valued float lexemes, so two cases diverge by design.
    let positives = [
        ("positive-v1.json", None, true),
        ("positive-optional-extension.json", None, true),
        ("positive-u64-version.json", Some(9223372036854775808), true),
        ("positive-integral-float-version.json", Some(1), true),
        (
            "positive-2pow53-float-version.json",
            Some(9007199254740992),
            true,
        ),
        (
            "positive-large-integral-float-version.json",
            Some(9007199254740993),
            true,
        ),
        (
            "positive-exact-u64max-float-version.json",
            Some(u64::MAX),
            false,
        ),
        ("positive-zero-negative-version.json", Some(0), true),
        ("positive-zero-exponent-version.json", Some(0), true),
        (
            "positive-extensions-version-before-explanation.json",
            Some(9007199254740993),
            true,
        ),
        (
            "positive-escaped-row-version-key.json",
            Some(9007199254740993),
            true,
        ),
        ("positive-duplicate-first-row-version.json", Some(2), true),
        ("positive-duplicate-later-row-version.json", None, true),
        ("positive-duplicate-escaped-row-version.json", Some(3), true),
    ];
    for (name, version, draft7_accepts) in positives {
        let (text, value) = example(name);
        assert_eq!(
            schema_valid(&value, &schema, &schema),
            draft7_accepts,
            "{name}"
        );
        match version {
            Some(version) => assert_eq!(
                preview::validate_v1(&text)
                    .expect(name)
                    .explanation
                    .inventory[0]
                    .version,
                version,
                "{name}"
            ),
            None => assert!(preview::validate_v1(&text).is_ok(), "{name}"),
        }
    }

    let malformed = [
        (
            "malformed-unknown-major.json",
            Some("aw-swe-preview/2"),
            false,
        ),
        (
            "malformed-noncanonical-schema.json",
            Some("aw-swe-preview/01"),
            false,
        ),
        ("malformed-unknown-field.json", None, false),
        ("malformed-unknown-nested-field.json", None, false),
        ("malformed-missing-required.json", None, false),
        ("malformed-unknown-mode.json", None, false),
        ("malformed-grants-gate.json", None, false),
        ("malformed-bad-oid.json", None, false),
        ("malformed-bad-status-role.json", None, false),
        ("malformed-missing-option-field.json", None, false),
        ("malformed-too-many-extensions.json", None, false),
        ("malformed-extension-leading-punctuation.json", None, false),
        ("malformed-version-overflow.json", None, false),
        ("malformed-fractional-version.json", None, false),
        ("malformed-float-overflow-version.json", None, false),
        ("malformed-float-overflow-u64max.json", None, false),
        ("malformed-lossy-float-version.json", None, true),
        ("malformed-negative-float-version.json", None, false),
        ("malformed-negative-nonzero-version.json", None, false),
        ("malformed-row-nested-extensions-version.json", None, false),
    ];
    for (name, expected_major, draft7_accepts) in malformed {
        let (text, value) = example(name);
        assert_eq!(
            schema_valid(&value, &schema, &schema),
            draft7_accepts,
            "{name}"
        );
        let verdict = preview::validate_v1(&text);
        if let Some(major) = expected_major {
            assert_eq!(
                verdict,
                Err(ValidationError::UnknownMajor(major.to_string())),
                "{name}"
            );
        } else {
            assert!(verdict.is_err(), "validate_v1 accepted {name}");
        }
    }
}

#[test]
fn text_and_json_agree_on_owner_and_verifier_provenance() {
    let fixture = Fixture::new(FixtureKind::Locked);
    let base = fixture.git(&["rev-parse", "HEAD~1"]);
    let head = fixture.git(&["rev-parse", "HEAD"]);
    let report = assert_valid_report(&fixture.run(&["--base", &base, "--head", &head, "--json"]));
    let text = stdout_text(&fixture.run(&["--base", &base, "--head", &head]));
    assert_text_matches_json(&text, &report);
    for row in report["explanation"]["inventory"]
        .as_array()
        .expect("inventory")
    {
        assert!(
            text.contains(&format!(
                "owner={} verifier={}",
                row["owner"].as_str().unwrap(),
                row["verifier"].as_str().unwrap()
            )),
            "text omits row ownership or verifier: {text}"
        );
    }
    for axis in report["explanation"]["planned_axes"]
        .as_array()
        .expect("planned axes")
    {
        assert!(
            text.contains(&format!("verifier={}", axis["verifier"].as_str().unwrap())),
            "text omits axis verifier: {text}"
        );
    }
}
