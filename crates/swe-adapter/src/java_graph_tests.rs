use super::*;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use swe_check::import_cycles::ImportCycleBinding;

struct TestSnapshot {
    root: PathBuf,
}

impl TestSnapshot {
    fn new(label: &str) -> Self {
        Self {
            root: unique_temp_dir(label),
        }
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.root.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("fixture dirs");
        }
        fs::write(&path, text).expect("fixture source");
    }

    fn write_bytes(&self, name: &str, bytes: &[u8]) {
        let path = self.root.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("fixture dirs");
        }
        fs::write(&path, bytes).expect("fixture source");
    }
}

impl Drop for TestSnapshot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn unique_temp_dir(label: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time after epoch")
        .as_nanos();
    let serial = COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "swe-java-graph-{label}-{stamp}-{serial}",
        label = label.replace(|c: char| !c.is_ascii_alphanumeric(), "-")
    ))
}

fn slice(name: &str, packages: &[&str]) -> JavaSliceDecl {
    JavaSliceDecl {
        name: name.to_string(),
        packages: packages.iter().map(|p| p.to_string()).collect(),
    }
}

fn topology() -> JavaGraphTopology {
    JavaGraphTopology {
        source_roots: vec!["src".to_string()],
        slices: vec![
            slice("api", &["com.example.api"]),
            slice("core", &["com.example.core"]),
            slice("util", &["com.example.util"]),
        ],
    }
}

fn binding() -> ImportCycleBinding<'static> {
    ImportCycleBinding {
        rule_id: "DEP-001",
        severity: "error",
    }
}

const GREETER: &str = "src/com/example/api/Greeter.java";
const SERVICE: &str = "src/com/example/core/Service.java";
const CLIENT: &str = "src/com/example/core/Client.java";

const GREETER_SOURCE: &str = "\
package com.example.api;

import com.example.core.Service;

public class Greeter {
    Service service;
}
";

const SERVICE_SOURCE: &str = "\
package com.example.core;

public class Service {
}
";

const CLIENT_SOURCE: &str = "\
package com.example.core;

import com.example.api.Greeter;

public class Client {
    Greeter greeter;
}
";

fn write_base_files(snapshot: &TestSnapshot) {
    snapshot.write(GREETER, GREETER_SOURCE);
    snapshot.write(SERVICE, SERVICE_SOURCE);
}

fn edge_paths(graph: &JavaPackageGraph) -> Vec<(String, String, String)> {
    graph
        .edges
        .iter()
        .map(|e| (e.from.clone(), e.to.clone(), e.path.clone()))
        .collect()
}

#[test]
fn new_edge_closes_cycle_through_unchanged_file() {
    let base = TestSnapshot::new("cycle-base");
    write_base_files(&base);
    let head = TestSnapshot::new("cycle-head");
    write_base_files(&head);
    // The only change is the new core -> api import; the
    // api -> core edge closing the cycle lives in the
    // unchanged Greeter.java.
    head.write(CLIENT, CLIENT_SOURCE);

    let head_graph = extract_graph(&head.root, &topology()).expect("head graph extracts");
    assert_eq!(
        edge_paths(&head_graph),
        [
            ("api".to_string(), "core".to_string(), GREETER.to_string()),
            ("core".to_string(), "api".to_string(), CLIENT.to_string()),
        ]
    );

    let evaluation = evaluate_snapshots(&base.root, &head.root, &topology(), &binding());
    assert!(evaluation.is_complete());
    assert_eq!(evaluation.findings.len(), 1);
    let finding = &evaluation.findings[0];
    assert_eq!(finding.rule_id, "DEP-001");
    assert_eq!(finding.path, CLIENT);
    assert_eq!(
        (
            finding.line,
            finding.column,
            finding.end_line,
            finding.end_column
        ),
        (3, 1, 3, 32)
    );
    assert_eq!(finding.cycle, ["core", "api", "core"]);
}

#[test]
fn new_fqn_reference_closes_cycle_at_its_span() {
    let base = TestSnapshot::new("fqn-cycle-base");
    write_base_files(&base);
    let head = TestSnapshot::new("fqn-cycle-head");
    write_base_files(&head);
    head.write(
        CLIENT,
        "package com.example.core;\n\npublic class Client {\n    com.example.api.Greeter greeter;\n}\n",
    );

    let evaluation = evaluate_snapshots(&base.root, &head.root, &topology(), &binding());
    assert!(evaluation.is_complete());
    assert_eq!(evaluation.findings.len(), 1);
    let finding = &evaluation.findings[0];
    assert_eq!(finding.path, CLIENT);
    assert_eq!((finding.line, finding.column), (4, 5));
    assert_eq!(finding.cycle, ["core", "api", "core"]);
}

#[test]
fn legacy_cycle_unchanged_is_clean() {
    let base = TestSnapshot::new("legacy-base");
    write_base_files(&base);
    base.write(CLIENT, CLIENT_SOURCE);
    let head = TestSnapshot::new("legacy-head");
    write_base_files(&head);
    head.write(CLIENT, CLIENT_SOURCE);

    let evaluation = evaluate_snapshots(&base.root, &head.root, &topology(), &binding());
    assert!(evaluation.is_complete());
    assert!(
        evaluation.findings.is_empty(),
        "legacy cycle must not be re-reported: {:?}",
        evaluation.findings
    );
}

#[test]
fn new_acyclic_edge_is_clean() {
    let base = TestSnapshot::new("acyclic-base");
    write_base_files(&base);
    base.write(
        "src/com/example/util/Ids.java",
        "package com.example.util;\n\npublic class Ids {\n}\n",
    );
    let head = TestSnapshot::new("acyclic-head");
    write_base_files(&head);
    head.write(
        "src/com/example/util/Ids.java",
        "package com.example.util;\n\npublic class Ids {\n}\n",
    );
    head.write(
        CLIENT,
        "package com.example.core;\n\nimport com.example.util.Ids;\n\npublic class Client {\n    Ids ids;\n}\n",
    );

    let head_graph = extract_graph(&head.root, &topology()).expect("head graph extracts");
    assert!(edge_paths(&head_graph).contains(&(
        "core".to_string(),
        "util".to_string(),
        CLIENT.to_string()
    )));

    let evaluation = evaluate_snapshots(&base.root, &head.root, &topology(), &binding());
    assert!(evaluation.is_complete());
    assert!(evaluation.findings.is_empty());
}

#[test]
fn pom_dependencies_are_not_graph_evidence() {
    // A POM dependency with no source import creates no edge,
    // even when the POM sits under the declared source root.
    let with_pom = TestSnapshot::new("pom-only");
    with_pom.write(
        GREETER,
        "package com.example.api;\n\npublic class Greeter {\n}\n",
    );
    with_pom.write(SERVICE, SERVICE_SOURCE);
    with_pom.write(
        "src/pom.xml",
        "<project><dependencies><dependency><groupId>com.example</groupId><artifactId>core</artifactId></dependency></dependencies></project>\n",
    );
    let pom_graph = extract_graph(&with_pom.root, &topology()).expect("graph extracts");
    assert!(
        pom_graph.edges.is_empty(),
        "POM dependency must not become an edge: {:?}",
        pom_graph.edges
    );

    // The same slices with a real source import and no POM do.
    let with_import = TestSnapshot::new("import-only");
    write_base_files(&with_import);
    let import_graph = extract_graph(&with_import.root, &topology()).expect("graph extracts");
    assert_eq!(
        edge_paths(&import_graph),
        [("api".to_string(), "core".to_string(), GREETER.to_string())]
    );
}

#[test]
fn wildcard_and_static_imports_create_edges() {
    let snapshot = TestSnapshot::new("wildcard-static");
    snapshot.write(
        GREETER,
        "package com.example.api;\n\nimport com.example.core.*;\nimport static com.example.util.Ids.next;\n\npublic class Greeter {\n}\n",
    );
    snapshot.write(SERVICE, SERVICE_SOURCE);
    snapshot.write(
        "src/com/example/util/Ids.java",
        "package com.example.util;\n\npublic class Ids {\n    public static int next() {\n        return 0;\n    }\n}\n",
    );

    let graph = extract_graph(&snapshot.root, &topology()).expect("graph extracts");
    assert_eq!(
        edge_paths(&graph),
        [
            ("api".to_string(), "core".to_string(), GREETER.to_string()),
            ("api".to_string(), "util".to_string(), GREETER.to_string()),
        ]
    );
}

#[test]
fn nested_type_import_resolves_to_its_package() {
    let snapshot = TestSnapshot::new("nested-type");
    snapshot.write(
        GREETER,
        "package com.example.api;\n\nimport com.example.core.Service.Inner;\n\npublic class Greeter {\n}\n",
    );
    snapshot.write(
        SERVICE,
        "package com.example.core;\n\npublic class Service {\n    public static class Inner {\n    }\n}\n",
    );

    let graph = extract_graph(&snapshot.root, &topology()).expect("graph extracts");
    assert_eq!(
        edge_paths(&graph),
        [("api".to_string(), "core".to_string(), GREETER.to_string())]
    );
}

#[test]
fn fully_qualified_reference_creates_edge() {
    let snapshot = TestSnapshot::new("fqn-ref");
    snapshot.write(
        GREETER,
        "package com.example.api;\n\npublic class Greeter {\n    com.example.core.Service service;\n}\n",
    );
    snapshot.write(SERVICE, SERVICE_SOURCE);

    let graph = extract_graph(&snapshot.root, &topology()).expect("graph extracts");
    assert_eq!(graph.edges.len(), 1);
    let edge = &graph.edges[0];
    assert_eq!(
        (edge.from.as_str(), edge.to.as_str(), edge.path.as_str()),
        ("api", "core", GREETER)
    );
    assert_eq!((edge.line, edge.column), (4, 5));
}

#[test]
fn comments_and_strings_do_not_create_edges() {
    let snapshot = TestSnapshot::new("comments-strings");
    snapshot.write(
        GREETER,
        "package com.example.api;\n\n// import com.example.core.Service;\n/* import com.example.util.Ids; */\npublic class Greeter {\n    String note = \"import com.example.core.Service;\";\n    String block = \"\"\"\n        import com.example.util.Ids;\n        \"\"\";\n}\n",
    );
    snapshot.write(SERVICE, SERVICE_SOURCE);
    snapshot.write(
        "src/com/example/util/Ids.java",
        "package com.example.util;\n\npublic class Ids {\n}\n",
    );

    let graph = extract_graph(&snapshot.root, &topology()).expect("graph extracts");
    assert!(
        graph.edges.is_empty(),
        "comment/string text must not become edges: {:?}",
        graph.edges
    );
}

#[test]
fn external_imports_produce_no_edge() {
    let snapshot = TestSnapshot::new("external");
    snapshot.write(
        GREETER,
        "package com.example.api;\n\nimport java.util.ArrayList;\nimport java.util.*;\nimport org.junit.jupiter.api.Test;\n\npublic class Greeter {\n    ArrayList<String> names;\n}\n",
    );

    let graph = extract_graph(&snapshot.root, &topology()).expect("graph extracts");
    assert!(graph.edges.is_empty());
    assert_eq!(
        graph
            .package_slices
            .get("com.example.api")
            .map(String::as_str),
        Some("api")
    );
}

#[test]
fn slices_group_packages_and_drop_intra_slice_edges() {
    let grouped = JavaGraphTopology {
        source_roots: vec!["src".to_string()],
        slices: vec![
            slice("api", &["com.example.api", "com.example.api.v1"]),
            slice("core", &["com.example.core"]),
        ],
    };
    let snapshot = TestSnapshot::new("slices");
    snapshot.write(
        "src/com/example/api/v1/Client.java",
        "package com.example.api.v1;\n\nimport com.example.api.Greeter;\nimport com.example.core.Service;\n\npublic class Client {\n}\n",
    );
    snapshot.write(
        GREETER,
        "package com.example.api;\n\npublic class Greeter {\n}\n",
    );
    snapshot.write(SERVICE, SERVICE_SOURCE);

    let graph = extract_graph(&snapshot.root, &grouped).expect("graph extracts");
    assert_eq!(
        graph
            .package_slices
            .get("com.example.api.v1")
            .map(String::as_str),
        Some("api")
    );
    assert_eq!(
        edge_paths(&graph),
        [(
            "api".to_string(),
            "core".to_string(),
            "src/com/example/api/v1/Client.java".to_string()
        )],
        "intra-slice api.v1 -> api dependency is not a graph edge"
    );
}

fn extraction_error(label: &str, files: &[(&str, &str)], topology: &JavaGraphTopology) -> String {
    let snapshot = TestSnapshot::new(label);
    for (path, content) in files {
        snapshot.write(path, content);
    }
    match extract_graph(&snapshot.root, topology) {
        Ok(graph) => panic!("expected extraction to fail, got edges {:?}", graph.edges),
        Err(err) => err.to_string(),
    }
}

#[test]
fn insufficient_extraction_is_incomplete() {
    let reason = extraction_error(
        "malformed-import",
        &[(
            GREETER,
            "package com.example.api;\n\nimport com.example.core.;\n\npublic class Greeter {\n}\n",
        )],
        &topology(),
    );
    assert!(
        reason.contains(GREETER) && reason.contains("malformed import"),
        "{reason}"
    );

    let reason = extraction_error(
        "missing-package",
        &[(GREETER, "public class Greeter {\n}\n")],
        &topology(),
    );
    assert!(
        reason.contains(GREETER) && reason.contains("no package declaration"),
        "{reason}"
    );

    let reason = extraction_error(
        "unclassified-package",
        &[(
            "src/com/example/other/Thing.java",
            "package com.example.other;\n\npublic class Thing {\n}\n",
        )],
        &topology(),
    );
    assert!(
        reason.contains("com.example.other") && reason.contains("no declared slice"),
        "{reason}"
    );

    let reason = extraction_error(
        "duplicate-type",
        &[
            (SERVICE, SERVICE_SOURCE),
            (
                "src/com/example/core/Duplicate.java",
                "package com.example.core;\n\nclass Service {\n}\n",
            ),
        ],
        &topology(),
    );
    assert!(
        reason.contains("com.example.core.Service") && reason.contains("Duplicate.java"),
        "{reason}"
    );

    let overlapping = JavaGraphTopology {
        source_roots: vec!["src".to_string()],
        slices: vec![
            slice("wide", &["com.example"]),
            slice("core", &["com.example.core"]),
        ],
    };
    let reason = extraction_error(
        "overlapping-selectors",
        &[(SERVICE, SERVICE_SOURCE)],
        &overlapping,
    );
    assert!(reason.contains("overlap"), "{reason}");

    let missing_root = JavaGraphTopology {
        source_roots: vec!["missing".to_string()],
        slices: topology().slices.clone(),
    };
    let reason = extraction_error("missing-root", &[(SERVICE, SERVICE_SOURCE)], &missing_root);
    assert!(
        reason.contains("missing") && reason.contains("source root"),
        "{reason}"
    );

    let reason = extraction_error(
        "empty-root",
        &[("src/readme.txt", "no java here\n")],
        &topology(),
    );
    assert!(
        reason.contains("src") && reason.contains("no Java sources"),
        "{reason}"
    );

    let snapshot = TestSnapshot::new("invalid-utf8");
    snapshot.write_bytes(
        GREETER,
        b"package com.example.api;\n\npublic class Greeter {\xff}\n",
    );
    let reason = extract_graph(&snapshot.root, &topology())
        .expect_err("invalid UTF-8 must fail")
        .to_string();
    assert!(
        reason.contains(GREETER) && reason.contains("UTF-8"),
        "{reason}"
    );
}

#[test]
fn head_extraction_failure_is_incomplete_not_clean() {
    let base = TestSnapshot::new("head-fail-base");
    write_base_files(&base);
    let head = TestSnapshot::new("head-fail-head");
    write_base_files(&head);
    head.write(
        CLIENT,
        "package com.example.core;\n\nimport com.example.api.;\n\npublic class Client {\n}\n",
    );

    let evaluation = evaluate_snapshots(&base.root, &head.root, &topology(), &binding());
    assert_eq!(evaluation.status, JavaGraphStatus::Incomplete);
    assert!(evaluation.findings.is_empty());
    let reason = evaluation.reason.expect("incomplete reason");
    assert!(
        reason.contains("head graph incomplete") && reason.contains(CLIENT),
        "{reason}"
    );

    let swapped = evaluate_snapshots(&head.root, &base.root, &topology(), &binding());
    assert_eq!(swapped.status, JavaGraphStatus::Incomplete);
    assert!(
        swapped
            .reason
            .expect("reason")
            .contains("base graph incomplete")
    );
}
