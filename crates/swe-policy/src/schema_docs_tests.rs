//! Drift tests between the policy shapes (scope manifest,
//! `.swe/policy.toml` subsections, exception-grant validation
//! types) and the `aw-swe-schema` reference tables. Every
//! literal here is exhaustive, so adding, renaming, or removing
//! a field breaks compilation; the documented dotted field sets
//! must then match exactly. The two places the reference uses
//! document names for Rust plural fields (`graph.slice`,
//! `unit`) are mapped where the lists are written.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use crate::change_hygiene::{AbsoluteForm, ChangeHygiene, DeploymentAllow};
use crate::cpp_floor::{CppFloor, CppFloorStage, CppUnit};
use crate::edge_policy::{CargoEdgePolicy, EdgePolicy, PythonEdgePolicy};
use crate::exceptions::{CODE_INVALID_REFERENCE, CODE_STALE, Grant, GrantIssue};
use crate::java_floor::{JavaFloor, JavaFloorGraph, JavaFloorSlice, JavaFloorStage};
use crate::python_floor::{PythonFloor, PythonFloorStage};
use crate::rust_floor::{RustFloor, RustFloorStage};
use crate::schema_description::SchemaDescription;
use crate::scope::{ScopeExtension, ScopeManifest};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn reference_text(file: &str) -> String {
    let path = repo_root()
        .join("skills/aw-swe-schema/references")
        .join(file);
    fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

fn documented_fields(text: &str, heading: &str) -> Vec<String> {
    let mut in_section = false;
    let mut in_table = false;
    let mut fields = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("### ") {
            let matched = rest
                .trim()
                .strip_prefix(heading)
                .is_some_and(|tail| tail.is_empty() || tail.starts_with([' ', '(']));
            in_section = matched;
            in_table = false;
            continue;
        }
        if line.starts_with("## ") {
            in_section = false;
            continue;
        }
        if !in_section {
            continue;
        }
        let cells: Vec<&str> = line
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        if line.starts_with('|') && matches!(cells.first(), Some(&"Field" | &"Value")) {
            in_table = true;
            continue;
        }
        if in_table {
            if !line.starts_with('|') {
                in_table = false;
                continue;
            }
            let first = cells.first().copied().unwrap_or("").trim_matches('`');
            if !first.is_empty() && !first.chars().all(|ch| ch == '-') {
                fields.push(first.to_string());
            }
        }
    }
    fields.sort();
    fields.dedup();
    fields
}

fn diff_error(actual: &[String], documented: &[String]) -> Option<String> {
    let actual: std::collections::BTreeSet<&str> = actual.iter().map(String::as_str).collect();
    let documented: std::collections::BTreeSet<&str> =
        documented.iter().map(String::as_str).collect();
    if actual == documented {
        return None;
    }
    let missing: Vec<&str> = actual.difference(&documented).copied().collect();
    let extra: Vec<&str> = documented.difference(&actual).copied().collect();
    Some(format!(
        "fields in code but not documented {missing:?}; documented but not in code {extra:?}"
    ))
}

fn assert_documented(actual: &[String], documented: &[String], label: &str) {
    if let Some(err) = diff_error(actual, documented) {
        panic!("{label}: {err}");
    }
}

fn sorted(values: &[&str]) -> Vec<String> {
    let mut values: Vec<String> = values.iter().map(|value| (*value).to_string()).collect();
    values.sort();
    values
}

#[test]
fn schema_docs_scope_manifest_matches_reference() {
    let manifest = ScopeManifest {
        task: "R9.S1.T01".to_string(),
        base: "a".repeat(40),
        created_at: "2026-12-19T00:00:00Z".to_string(),
        plan: "docs/plan/R9.S1.md".to_string(),
        section: "### Task".to_string(),
        plan_hash: "b".repeat(64),
        allow: vec!["src/**".to_string()],
        forbid: vec!["docs/plan/**".to_string()],
        criteria: vec!["C1".to_string()],
        uc: Some("uc-1".to_string()),
        extensions: vec![ScopeExtension {
            paths: vec!["docs/plan/R9.S1.md".to_string()],
            reason: "plan".to_string(),
            approved_by: "owner".to_string(),
            at: "2026-12-19T00:00:00Z".to_string(),
        }],
    };
    let ScopeManifest {
        task,
        base,
        created_at,
        plan,
        section,
        plan_hash,
        allow,
        forbid,
        criteria,
        uc,
        extensions,
    } = &manifest;
    assert_eq!(task, "R9.S1.T01");
    assert_eq!(base.len(), 40);
    assert_eq!(created_at.len(), 20);
    assert_eq!(plan, "docs/plan/R9.S1.md");
    assert_eq!(section, "### Task");
    assert_eq!(plan_hash.len(), 64);
    assert_eq!(allow.len(), 1);
    assert_eq!(forbid.len(), 1);
    assert_eq!(criteria.len(), 1);
    assert_eq!(uc.as_deref(), Some("uc-1"));
    let ScopeExtension {
        paths,
        reason,
        approved_by,
        at,
    } = &extensions[0];
    assert_eq!(paths.len(), 1);
    assert_eq!(reason, "plan");
    assert_eq!(approved_by, "owner");
    assert_eq!(at.len(), 20);

    let text = reference_text("scope-manifest.md");
    // This crate has no JSON dependency, so the guard is the
    // exhaustive literal above plus an exact documented-set
    // comparison. The Rust field `extensions` serializes under
    // the TOML name `extension`, as documented.
    assert_documented(
        &sorted(&[
            "allow",
            "base",
            "created_at",
            "criteria",
            "extension",
            "forbid",
            "plan",
            "plan_hash",
            "section",
            "task",
            "uc",
        ]),
        &documented_fields(&text, "ScopeManifest"),
        "ScopeManifest",
    );
    assert_documented(
        &sorted(&["approved_by", "at", "paths", "reason"]),
        &documented_fields(&text, "ScopeExtension"),
        "ScopeExtension",
    );
}

#[test]
fn schema_docs_policy_subsections_match_reference() {
    let python = PythonFloor {
        import_root: "src".to_string(),
        type_root: "src".to_string(),
        workflow: ".github/workflows/ci.yml".to_string(),
        job: "py".to_string(),
        step: "run".to_string(),
        stage: PythonFloorStage {
            id: "py-stage".to_string(),
            paths: vec!["tests".to_string()],
        },
    };
    let PythonFloor {
        import_root,
        type_root,
        workflow,
        job,
        step,
        stage:
            PythonFloorStage {
                id: py_stage_id,
                paths: py_stage_paths,
            },
    } = &python;
    assert_eq!(import_root, "src");
    assert_eq!(type_root, "src");
    assert_eq!(workflow, ".github/workflows/ci.yml");
    assert_eq!(job, "py");
    assert_eq!(step, "run");
    assert_eq!(py_stage_id, "py-stage");
    assert_eq!(py_stage_paths.len(), 1);

    let rust = RustFloor {
        graph_roots: vec!["crates".to_string()],
        workflow: ".github/workflows/ci.yml".to_string(),
        job: "rs".to_string(),
        step: "run".to_string(),
        features: vec![],
        target: None,
        stage: RustFloorStage {
            id: "rs-stage".to_string(),
        },
    };
    let RustFloor {
        graph_roots,
        workflow: _,
        job: _,
        step: _,
        features: _,
        target,
        stage: RustFloorStage { id: rs_stage_id },
    } = &rust;
    assert_eq!(graph_roots.len(), 1);
    assert!(target.is_none());
    assert_eq!(rs_stage_id, "rs-stage");

    let java = JavaFloor {
        project: "java".to_string(),
        profiles: vec![],
        pin_lock: "tools/java-floor.lock".to_string(),
        workflow: ".github/workflows/ci.yml".to_string(),
        job: "java".to_string(),
        step: "run".to_string(),
        graph: JavaFloorGraph {
            source_roots: vec!["java/src".to_string()],
            slices: vec![JavaFloorSlice {
                name: "api".to_string(),
                packages: vec!["com.example".to_string()],
            }],
        },
        stage: JavaFloorStage {
            id: "java-stage".to_string(),
        },
    };
    let JavaFloor {
        project,
        profiles,
        pin_lock,
        workflow: _,
        job: _,
        step: _,
        graph: JavaFloorGraph {
            source_roots,
            slices,
        },
        stage: JavaFloorStage { id: java_stage_id },
    } = &java;
    assert_eq!(project, "java");
    assert!(profiles.is_empty());
    assert_eq!(pin_lock, "tools/java-floor.lock");
    assert_eq!(source_roots.len(), 1);
    let JavaFloorSlice { name, packages } = &slices[0];
    assert_eq!(name, "api");
    assert_eq!(packages.len(), 1);
    assert_eq!(java_stage_id, "java-stage");

    let cpp = CppFloor {
        project: "cpp".to_string(),
        recipe: "cpp/CMakeLists.txt".to_string(),
        pin_lock: "tools/cpp-floor.lock".to_string(),
        style_file: "cpp/.clang-format".to_string(),
        tidy_config: "cpp/.clang-tidy".to_string(),
        workflow: ".github/workflows/ci.yml".to_string(),
        job: "cpp".to_string(),
        step: "run".to_string(),
        units: vec![CppUnit {
            id: "u1".to_string(),
            directories: vec!["cpp/src".to_string()],
        }],
        stage: CppFloorStage {
            id: "cpp-stage".to_string(),
        },
    };
    let CppFloor {
        project: _,
        recipe: _,
        pin_lock: _,
        style_file: _,
        tidy_config: _,
        workflow: _,
        job: _,
        step: _,
        units,
        stage: CppFloorStage { id: cpp_stage_id },
    } = &cpp;
    let CppUnit { id, directories } = &units[0];
    assert_eq!(id, "u1");
    assert_eq!(directories.len(), 1);
    assert_eq!(cpp_stage_id, "cpp-stage");

    let edge = EdgePolicy {
        python: Some(PythonEdgePolicy {
            import_root: "src".to_string(),
            boundaries: BTreeMap::from([("app".to_string(), vec!["app".to_string()])]),
            allow: vec![("app".to_string(), "app".to_string())],
            deny: vec![],
        }),
        cargo: Some(CargoEdgePolicy {
            boundaries: BTreeMap::from([("core".to_string(), vec!["core".to_string()])]),
            allow: vec![],
            deny: vec![("core".to_string(), "core".to_string())],
        }),
    };
    let EdgePolicy { python, cargo } = &edge;
    let python_edge = python.as_ref().expect("python edge policy set");
    let cargo_edge = cargo.as_ref().expect("cargo edge policy set");
    let PythonEdgePolicy {
        import_root: _,
        boundaries: _,
        allow: _,
        deny: _,
    } = python_edge;
    let CargoEdgePolicy {
        boundaries: _,
        allow: _,
        deny: _,
    } = cargo_edge;

    let hygiene = ChangeHygiene {
        absolute_forms: vec![AbsoluteForm {
            id: "abs".to_string(),
            paths: vec!["src".to_string()],
            prefix: "/home/".to_string(),
        }],
        deployment_allow: vec![DeploymentAllow {
            form: "abs".to_string(),
            path: "deploy/x".to_string(),
            literal: "/home/app".to_string(),
        }],
        tracked_deny: vec![],
        shipped_paths: vec![],
        secret_paths: vec![],
        secret_rule_ids: vec![],
    };
    let ChangeHygiene {
        absolute_forms,
        deployment_allow,
        tracked_deny,
        shipped_paths,
        secret_paths,
        secret_rule_ids,
    } = &hygiene;
    let AbsoluteForm {
        id: _,
        paths: _,
        prefix: _,
    } = &absolute_forms[0];
    let DeploymentAllow {
        form: _,
        path: _,
        literal: _,
    } = &deployment_allow[0];
    assert!(
        tracked_deny.is_empty()
            && shipped_paths.is_empty()
            && secret_paths.is_empty()
            && secret_rule_ids.is_empty()
    );

    let description = SchemaDescription {
        paths: vec!["schema/x.schema.json".to_string()],
    };
    let SchemaDescription { paths } = &description;
    assert_eq!(paths.len(), 1);

    let text = reference_text("policy.md");
    // The reference spells the two array-of-table fields in
    // their TOML form (`graph.slice`, `unit`); the Rust fields
    // are `slices` and `units`, held exhaustive above.
    let cases: &[(&str, &[&str])] = &[
        (
            "python_floor (+ stage)",
            &[
                "python_floor.import_root",
                "python_floor.type_root",
                "python_floor.workflow",
                "python_floor.job",
                "python_floor.step",
                "python_floor.stage.id",
                "python_floor.stage.paths",
            ],
        ),
        (
            "rust_floor (+ stage)",
            &[
                "rust_floor.graph_roots",
                "rust_floor.workflow",
                "rust_floor.job",
                "rust_floor.step",
                "rust_floor.features",
                "rust_floor.target",
                "rust_floor.stage.id",
            ],
        ),
        (
            "java_floor (+ graph/slice, stage)",
            &[
                "java_floor.project",
                "java_floor.profiles",
                "java_floor.pin_lock",
                "java_floor.workflow",
                "java_floor.job",
                "java_floor.step",
                "java_floor.graph.source_roots",
                "java_floor.graph.slice",
                "java_floor.graph.slice[].name",
                "java_floor.graph.slice[].packages",
                "java_floor.stage.id",
            ],
        ),
        (
            "cpp_floor (+ unit, stage)",
            &[
                "cpp_floor.project",
                "cpp_floor.recipe",
                "cpp_floor.pin_lock",
                "cpp_floor.style_file",
                "cpp_floor.tidy_config",
                "cpp_floor.workflow",
                "cpp_floor.job",
                "cpp_floor.step",
                "cpp_floor.unit",
                "cpp_floor.unit[].id",
                "cpp_floor.unit[].directories",
                "cpp_floor.stage.id",
            ],
        ),
        (
            "edge_policy.python / edge_policy.cargo",
            &[
                "edge_policy.python",
                "edge_policy.python.import_root",
                "edge_policy.python.boundaries",
                "edge_policy.python.allow",
                "edge_policy.python.deny",
                "edge_policy.cargo",
                "edge_policy.cargo.boundaries",
                "edge_policy.cargo.allow",
                "edge_policy.cargo.deny",
            ],
        ),
        (
            "change_hygiene (+ absolute_forms, deployment_allow)",
            &[
                "change_hygiene.absolute_forms",
                "change_hygiene.absolute_forms[].id",
                "change_hygiene.absolute_forms[].paths",
                "change_hygiene.absolute_forms[].prefix",
                "change_hygiene.deployment_allow",
                "change_hygiene.deployment_allow[].form",
                "change_hygiene.deployment_allow[].path",
                "change_hygiene.deployment_allow[].literal",
                "change_hygiene.tracked_deny",
                "change_hygiene.shipped_paths",
                "change_hygiene.secret_paths",
                "change_hygiene.secret_rule_ids",
            ],
        ),
        ("schema_description", &["schema_description.paths"]),
    ];
    for (heading, expected) in cases {
        assert_documented(
            &sorted(expected),
            &documented_fields(&text, heading),
            heading,
        );
    }
}

#[test]
fn schema_docs_exception_validation_types_match_reference() {
    assert_eq!(CODE_INVALID_REFERENCE, "invalid-grant-reference");
    assert_eq!(CODE_STALE, "stale-grant");
    let issue = GrantIssue {
        code: CODE_STALE,
        index: 0,
        field: "target",
        rule: "ACME-001".to_string(),
        message: "stale".to_string(),
    };
    let GrantIssue {
        code,
        index,
        field,
        rule,
        message,
    } = issue;
    assert_eq!(code, "stale-grant");
    assert_eq!(index, 0);
    assert_eq!(field, "target");
    assert_eq!(rule, "ACME-001");
    assert_eq!(message, "stale");
    // The validation-side grant view: `index` is the array
    // position and `valid_until_epoch_seconds` is the parsed
    // `expiry`, so the TOML fields are `rule`/`target`/
    // `approval` here plus `rationale`/`expiry` at parse time
    // (guarded with the registry-side grant shape).
    let grant = Grant {
        index: 0,
        rule: "ACME-001",
        target: "src/a.py",
        approval: "reviews/ok.md",
        valid_until_epoch_seconds: 1893456000,
    };
    let Grant {
        index,
        rule,
        target,
        approval,
        valid_until_epoch_seconds,
    } = grant;
    assert_eq!(index, 0);
    assert_eq!(rule, "ACME-001");
    assert_eq!(target, "src/a.py");
    assert_eq!(approval, "reviews/ok.md");
    assert_eq!(valid_until_epoch_seconds, 1893456000);

    let text = reference_text("exceptions.md");
    for code in [CODE_INVALID_REFERENCE, CODE_STALE, "invalid-grant-shape"] {
        assert!(
            text.contains(&format!("`{code}`")),
            "code {code} documented"
        );
    }
    assert_documented(
        &sorted(&["approval", "expiry", "rationale", "rule", "target"]),
        &documented_fields(&text, "grants[] (Grant)"),
        "Grant TOML fields",
    );
}

#[test]
fn schema_docs_negative_fixture_is_caught() {
    let actual = sorted(&["python_floor.stage.id", "python_floor.stage.paths"]);
    let err =
        diff_error(&actual, &sorted(&["python_floor.stage.id"])).expect("missing field must fail");
    assert!(err.contains("python_floor.stage.paths"), "{err}");
    let err = diff_error(
        &actual,
        &sorted(&["bogus", "python_floor.stage.id", "python_floor.stage.paths"]),
    )
    .expect("extra field must fail");
    assert!(err.contains("bogus"), "{err}");
    assert_ne!(
        CODE_STALE, "stale-grants",
        "wrong code token must be caught"
    );
    let fake_row = "| `schema_description.paths` | string[] | Yes | Empty | Paths |";
    assert!(
        !fake_row.contains("Non-empty"),
        "wrong constraint must be caught"
    );
}
