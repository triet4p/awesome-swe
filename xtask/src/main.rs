mod change_hygiene;
mod change_hygiene_cases;
mod cpp_floor;
mod cpp_floor_cases;
mod cpp_floor_joint_cases;
mod discovery_reference_package;
mod docs;
mod doctor_cases;
mod edge_policy;
mod edge_policy_cases;
mod java_floor;
mod java_floor_cases;
mod java_floor_joint_cases;
mod omp_reference_package;
mod pilot;
mod pilot_policy;
mod pilot_policy_cases;
mod planner_reference_package;
mod plugin_v1;
mod plugin_v1_cases;
mod plugin_v1_required_cases;
mod protected_inputs;
mod protected_inputs_cases;
mod python_floor;
mod python_floor_cases;
mod r1;
mod reference_package;
mod release_check;
mod release_package;
mod release_support;
mod rust_floor;
mod rust_floor_cases;
mod schema_description;
mod schema_description_cases;
mod schema_docs;
mod scope_registry;
mod scope_registry_cases;
mod seam;
mod seam_cases;
mod skills_content;
mod skills_install;
mod verification_reference_package;

use std::ffi::OsString;
const USAGE: &str = "Usage: cargo xtask [--help]\n       cargo xtask release-check change-hygiene\n       cargo xtask release-check cpp-floor\n       cargo xtask release-check edge-policy\n       cargo xtask release-check java-floor\n       cargo xtask release-check pilot\n       cargo xtask release-check pilot-policy\n       cargo xtask release-check plugin-v1\n       cargo xtask release-check protected-inputs\n       cargo xtask release-check python-floor\n       cargo xtask release-check r1\n       cargo xtask release-check r2\n       cargo xtask release-check r3\n       cargo xtask release-check r4\n       cargo xtask release-check r5\n       cargo xtask release-check r6\n       cargo xtask release-check rust-floor\n       cargo xtask release-check schema-description\n       cargo xtask release-check schema-docs\n       cargo xtask release-check scope-registry\n       cargo xtask release-check seam\n       cargo xtask release-check skills-content\n       cargo xtask release-check skills-install\n       cargo xtask docs rules [--check]\n       cargo xtask docs cli [--check]\n       cargo xtask release-package [--output <dir>] [--allow-dirty]\n       cargo xtask release-package --reference [--output <dir>]\n       cargo xtask release-package --omp-reference [--output <dir>]\n       cargo xtask release-package --discovery-reference [--output <dir>]\n       cargo xtask release-package --planner-reference [--output <dir>]\n       cargo xtask release-package --verification-reference [--output <dir>]";

enum Decision {
    Help,
    ChangeHygiene,
    CppFloor,
    EdgePolicy,
    JavaFloor,
    Pilot,
    PilotPolicy,
    PluginV1,
    R1,
    R2,
    R3,
    R4,
    R5,
    R6,
    RustFloor,
    ProtectedInputs,
    PythonFloor,
    SchemaDescription,
    SchemaDocs,
    ScopeRegistry,
    Seam,
    SkillsContent,
    SkillsInstall,
    Docs {
        check: bool,
    },
    DocsCli {
        check: bool,
    },
    ReferencePackage {
        output: Option<String>,
    },
    OmpReferencePackage {
        output: Option<String>,
    },
    DiscoveryReferencePackage {
        output: Option<String>,
    },
    PlannerReferencePackage {
        output: Option<String>,
    },
    VerificationReferencePackage {
        output: Option<String>,
    },
    ReleasePackage {
        output: Option<String>,
        allow_dirty: bool,
    },
    Unsupported(String),
}

fn decide(args: &[OsString]) -> Decision {
    let texts: Vec<Option<&str>> = args.iter().map(|arg| arg.to_str()).collect();
    match texts.as_slice() {
        [] | [Some("--help")] => Decision::Help,
        [Some("release-check"), Some("change-hygiene")] => Decision::ChangeHygiene,
        [Some("release-check"), Some("cpp-floor")] => Decision::CppFloor,
        [Some("release-check"), Some("edge-policy")] => Decision::EdgePolicy,
        [Some("release-check"), Some("java-floor")] => Decision::JavaFloor,
        [Some("release-check"), Some("pilot")] => Decision::Pilot,
        [Some("release-check"), Some("pilot-policy")] => Decision::PilotPolicy,
        [Some("release-check"), Some("plugin-v1")] => Decision::PluginV1,
        [Some("release-check"), Some("scope-registry")] => Decision::ScopeRegistry,
        [Some("release-check"), Some("seam")] => Decision::Seam,
        [Some("release-check"), Some("skills-content")] => Decision::SkillsContent,
        [Some("release-check"), Some("skills-install")] => Decision::SkillsInstall,
        [Some("release-check"), Some("python-floor")] => Decision::PythonFloor,
        [Some("release-check"), Some("protected-inputs")] => Decision::ProtectedInputs,
        [Some("release-check"), Some("r1")] => Decision::R1,
        [Some("release-check"), Some("r2")] => Decision::R2,
        [Some("release-check"), Some("r3")] => Decision::R3,
        [Some("release-check"), Some("r4")] => Decision::R4,
        [Some("release-check"), Some("r5")] => Decision::R5,
        [Some("release-check"), Some("r6")] => Decision::R6,
        [Some("release-check"), Some("rust-floor")] => Decision::RustFloor,
        [Some("release-check"), Some("schema-description")] => Decision::SchemaDescription,
        [Some("release-check"), Some("schema-docs")] => Decision::SchemaDocs,
        [Some("docs"), Some("rules")] => Decision::Docs { check: false },
        [Some("docs"), Some("rules"), Some("--check")] => Decision::Docs { check: true },
        [Some("docs"), Some("cli")] => Decision::DocsCli { check: false },
        [Some("docs"), Some("cli"), Some("--check")] => Decision::DocsCli { check: true },
        [Some("release-package"), Some("--omp-reference")] => {
            Decision::OmpReferencePackage { output: None }
        }
        [Some("release-package"), Some("--omp-reference"), Some("--output"), Some(dir)]
            if !dir.is_empty() =>
        {
            Decision::OmpReferencePackage {
                output: Some(dir.to_string()),
            }
        }
        [Some("release-package"), Some("--omp-reference"), Some("--output"), Some("")]
        | [Some("release-package"), Some("--omp-reference"), Some("--output")]
        | [Some("release-package"), Some("--omp-reference"), Some("--allow-dirty")]
        | [Some("release-package"), Some("--allow-dirty"), Some("--omp-reference")] => {
            Decision::Unsupported(
                "OMP reference packages require --output <dir> when supplied and do not accept --allow-dirty"
                    .to_string(),
            )
        }
        [Some("release-package"), Some("--planner-reference")] => {
            Decision::PlannerReferencePackage { output: None }
        }
        [Some("release-package"), Some("--planner-reference"), Some("--output"), Some(dir)]
            if !dir.is_empty() =>
        {
            Decision::PlannerReferencePackage {
                output: Some(dir.to_string()),
            }
        }
        [Some("release-package"), Some("--planner-reference"), Some("--output"), Some("")]
        | [Some("release-package"), Some("--planner-reference"), Some("--output")]
        | [Some("release-package"), Some("--planner-reference"), Some("--allow-dirty")]
        | [Some("release-package"), Some("--allow-dirty"), Some("--planner-reference")] => {
            Decision::Unsupported(
                "planner reference packages require --output <dir> when supplied and do not accept --allow-dirty"
                    .to_string(),
            )
        }
        [Some("release-package"), Some("--verification-reference")] => {
            Decision::VerificationReferencePackage { output: None }
        }
        [Some("release-package"), Some("--verification-reference"), Some("--output"), Some(dir)]
            if !dir.is_empty() =>
        {
            Decision::VerificationReferencePackage {
                output: Some(dir.to_string()),
            }
        }
        [Some("release-package"), Some("--verification-reference"), Some("--output"), Some("")]
        | [Some("release-package"), Some("--verification-reference"), Some("--output")]
        | [Some("release-package"), Some("--verification-reference"), Some("--allow-dirty")]
        | [Some("release-package"), Some("--allow-dirty"), Some("--verification-reference")] => {
            Decision::Unsupported(
                "verification reference packages require --output <dir> when supplied and do not accept --allow-dirty"
                    .to_string(),
            )
        }
        [Some("release-package"), Some("--discovery-reference")] => {
            Decision::DiscoveryReferencePackage { output: None }
        }
        [Some("release-package"), Some("--discovery-reference"), Some("--output"), Some(dir)]
            if !dir.is_empty() =>
        {
            Decision::DiscoveryReferencePackage {
                output: Some(dir.to_string()),
            }
        }
        [Some("release-package"), Some("--discovery-reference"), Some("--output"), Some("")]
        | [Some("release-package"), Some("--discovery-reference"), Some("--output")]
        | [Some("release-package"), Some("--discovery-reference"), Some("--allow-dirty")]
        | [Some("release-package"), Some("--allow-dirty"), Some("--discovery-reference")] => {
            Decision::Unsupported(
                "discovery reference packages require --output <dir> when supplied and do not accept --allow-dirty"
                    .to_string(),
            )
        }
        [Some("release-package"), Some("--reference")] => {
            Decision::ReferencePackage { output: None }
        }
        [Some("release-package"), Some("--reference"), Some("--output"), Some(dir)]
            if !dir.is_empty() =>
        {
            Decision::ReferencePackage {
                output: Some(dir.to_string()),
            }
        }
        [Some("release-package"), Some("--reference"), Some("--output"), Some("")]
        | [Some("release-package"), Some("--reference"), Some("--output")]
        | [Some("release-package"), Some("--reference"), Some("--allow-dirty")]
        | [Some("release-package"), Some("--allow-dirty"), Some("--reference")] => {
            Decision::Unsupported(
                "reference packages require --output <dir> when supplied and do not accept --allow-dirty"
                    .to_string(),
            )
        }
        [Some("release-package")] => Decision::ReleasePackage {
            output: None,
            allow_dirty: false,
        },
        [Some("release-package"), Some("--allow-dirty")] => Decision::ReleasePackage {
            output: None,
            allow_dirty: true,
        },
        [Some("release-package"), Some("--output"), Some(dir), Some("--allow-dirty")] => {
            Decision::ReleasePackage {
                output: Some(dir.to_string()),
                allow_dirty: true,
            }
        }
        [Some("release-package"), Some("--allow-dirty"), Some("--output"), Some(dir)] => {
            Decision::ReleasePackage {
                output: Some(dir.to_string()),
                allow_dirty: true,
            }
        }
        [Some("release-package"), Some("--output"), Some(dir)] => Decision::ReleasePackage {
            output: Some(dir.to_string()),
            allow_dirty: false,
        },
        [Some("release-package"), Some("--output")] => Decision::Unsupported(
            "missing value for `--output`; expected `release-package [--output <dir>] [--allow-dirty]`"
                .to_string(),
        ),
        [Some("release-package"), Some("--output"), None, ..] => {
            Decision::Unsupported("invalid `--output` value".to_string())
        }
        [Some("release-package"), Some("--output"), Some(""), ..] => {
            Decision::Unsupported("empty `--output` value".to_string())
        }
        [Some("release-package"), extra, ..] => Decision::Unsupported(format!(
            "unexpected or unknown argument for `release-package`: {}; expected `release-package [--output <dir>] [--allow-dirty]`",
            extra.unwrap_or("invalid UTF-8 argument")
        )),
        [Some("--help"), extra, ..] => Decision::Unsupported(format!(
            "unexpected extra argument: {}",
            extra.unwrap_or("invalid UTF-8 argument")
        )),
        [Some("release-check")] => Decision::Unsupported(
            "missing suite; expected `change-hygiene`, `cpp-floor`, `edge-policy`, `java-floor`, `pilot`, `pilot-policy`, `plugin-v1`, `protected-inputs`, `python-floor`, `r1`, `r2`, `r3`, `r4`, `r5`, `r6`, `rust-floor`, `schema-description`, `schema-docs`, `scope-registry`, `seam`, `skills-content`, `skills-install`"
            .to_string(),
        ),
        | [Some("release-check"), Some("change-hygiene"), extra, ..]
        | [Some("release-check"), Some("cpp-floor"), extra, ..]
        | [Some("release-check"), Some("edge-policy"), extra, ..]
        | [Some("release-check"), Some("java-floor"), extra, ..]
        | [Some("release-check"), Some("pilot"), extra, ..]
        | [Some("release-check"), Some("pilot-policy"), extra, ..]
        | [Some("release-check"), Some("plugin-v1"), extra, ..]
        | [Some("release-check"), Some("r1"), extra, ..]
        | [Some("release-check"), Some("r2"), extra, ..]
        | [Some("release-check"), Some("r3"), extra, ..]
        | [Some("release-check"), Some("r4"), extra, ..]
        | [Some("release-check"), Some("r5"), extra, ..]
        | [Some("release-check"), Some("r6"), extra, ..]
        | [Some("release-check"), Some("rust-floor"), extra, ..]
        | [Some("release-check"), Some("protected-inputs"), extra, ..]
        | [Some("release-check"), Some("python-floor"), extra, ..]
        | [Some("release-check"), Some("schema-description"), extra, ..]
        | [Some("release-check"), Some("schema-docs"), extra, ..]
        | [Some("release-check"), Some("scope-registry"), extra, ..]
        | [Some("release-check"), Some("seam"), extra, ..]
        | [Some("release-check"), Some("skills-content"), extra, ..]
        | [Some("release-check"), Some("skills-install"), extra, ..] => {
            Decision::Unsupported(format!(
                "unexpected extra argument: {}",
                extra.unwrap_or("invalid UTF-8 argument")
            ))
        }
        [Some("release-check"), Some(suite)] => Decision::Unsupported(format!(
            "unknown suite `{suite}`; expected `change-hygiene`, `cpp-floor`, `edge-policy`, `java-floor`, `pilot`, `pilot-policy`, `plugin-v1`, `protected-inputs`, `python-floor`, `r1`, `r2`, `r3`, `r4`, `r5`, `r6`, `rust-floor`, `schema-description`, `schema-docs`, `scope-registry`, `seam`, `skills-content`, `skills-install`"
        )),
        [Some("release-check"), None, ..] => {
            Decision::Unsupported("invalid suite argument".to_string())
        }
        [Some("docs")] => {
            Decision::Unsupported("missing docs target; expected `rules` or `cli`".to_string())
        }
        [Some("docs"), Some("rules"), extra, ..] => Decision::Unsupported(format!(
            "unexpected extra argument: {}",
            extra.unwrap_or("invalid UTF-8 argument")
        )),
        [Some("docs"), Some("cli"), extra, ..] => Decision::Unsupported(format!(
            "unexpected extra argument: {}",
            extra.unwrap_or("invalid UTF-8 argument")
        )),
        [Some("docs"), Some(target), ..] => {
            Decision::Unsupported(format!(
                "unknown docs target `{target}`; expected `rules` or `cli`"
            ))
        }
        [Some("docs"), None, ..] => {
            Decision::Unsupported("invalid docs target argument".to_string())
        }
        [Some(first), ..] => Decision::Unsupported(format!("unsupported argument: {first}")),
        [None, ..] => Decision::Unsupported("unsupported argument".to_string()),
    }
}

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match decide(&args) {
        Decision::Help => println!("{USAGE}"),
        Decision::ChangeHygiene => std::process::exit(change_hygiene::run()),
        Decision::CppFloor => std::process::exit(cpp_floor::run()),
        Decision::EdgePolicy => std::process::exit(edge_policy::run()),
        Decision::JavaFloor => std::process::exit(java_floor::run()),
        Decision::Pilot => std::process::exit(pilot::run()),
        Decision::PilotPolicy => std::process::exit(pilot_policy::run()),
        Decision::PluginV1 => std::process::exit(plugin_v1::run()),
        Decision::R1 => std::process::exit(r1::run()),
        Decision::R2 => std::process::exit(release_check::run()),
        Decision::R3 => std::process::exit(release_check::run_r3()),
        Decision::R4 => std::process::exit(release_check::run_r4()),
        Decision::R5 => std::process::exit(release_check::run_r5()),
        Decision::R6 => std::process::exit(release_check::run_r6()),
        Decision::RustFloor => std::process::exit(rust_floor::run()),
        Decision::PythonFloor => std::process::exit(python_floor::run()),
        Decision::ProtectedInputs => std::process::exit(protected_inputs::run()),
        Decision::SchemaDescription => std::process::exit(schema_description::run()),
        Decision::SchemaDocs => std::process::exit(schema_docs::run()),
        Decision::ScopeRegistry => std::process::exit(scope_registry::run()),
        Decision::Seam => std::process::exit(seam::run()),
        Decision::SkillsContent => std::process::exit(skills_content::run()),
        Decision::SkillsInstall => std::process::exit(skills_install::run()),
        Decision::Docs { check } => std::process::exit(docs::run(check)),
        Decision::DocsCli { check } => std::process::exit(docs::run_cli(check)),
        Decision::ReferencePackage { output } => std::process::exit(reference_package::run(output)),
        Decision::OmpReferencePackage { output } => {
            std::process::exit(omp_reference_package::run(output))
        }
        Decision::DiscoveryReferencePackage { output } => {
            std::process::exit(discovery_reference_package::run(output))
        }
        Decision::PlannerReferencePackage { output } => {
            std::process::exit(planner_reference_package::run(output))
        }
        Decision::VerificationReferencePackage { output } => {
            std::process::exit(verification_reference_package::run(output))
        }
        Decision::ReleasePackage {
            output,
            allow_dirty,
        } => std::process::exit(release_package::run(output, allow_dirty)),
        Decision::Unsupported(message) => {
            eprintln!("error: {message}\n{USAGE}");
            std::process::exit(2);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn decide_text(args: &[&str]) -> Decision {
        let args = args.iter().map(OsString::from).collect::<Vec<_>>();
        decide(&args)
    }

    #[test]
    fn release_package_reference_routes_to_separate_path() {
        assert!(matches!(
            decide_text(&["release-package", "--reference", "--output", "dist"]),
            Decision::ReferencePackage { output: Some(path) } if path == "dist"
        ));
        assert!(matches!(
            decide_text(&["release-package", "--reference"]),
            Decision::ReferencePackage { output: None }
        ));
    }

    #[test]
    fn release_package_omp_reference_routes_to_separate_path() {
        assert!(matches!(
            decide_text(&["release-package", "--omp-reference"]),
            Decision::OmpReferencePackage { output: None }
        ));
        assert!(matches!(
            decide_text(&[
                "release-package",
                "--omp-reference",
                "--output",
                ".tmp/omp-reference"
            ]),
            Decision::OmpReferencePackage { output: Some(path) } if path == ".tmp/omp-reference"
        ));
    }

    #[test]
    fn release_package_omp_reference_rejects_allow_dirty() {
        assert!(matches!(
            decide_text(&["release-package", "--omp-reference", "--allow-dirty"]),
            Decision::Unsupported(message) if message.contains("do not accept --allow-dirty")
        ));
        assert!(matches!(
            decide_text(&["release-package", "--allow-dirty", "--omp-reference"]),
            Decision::Unsupported(message) if message.contains("do not accept --allow-dirty")
        ));
    }

    #[test]
    fn release_package_reference_rejects_allow_dirty() {
        assert!(matches!(
            decide_text(&["release-package", "--reference", "--allow-dirty"]),
            Decision::Unsupported(message) if message.contains("do not accept --allow-dirty")
        ));
    }

    #[test]
    fn discovery_reference_package_routes_to_separate_path() {
        assert!(matches!(
            decide_text(&["release-package", "--discovery-reference"]),
            Decision::DiscoveryReferencePackage { output: None }
        ));
        assert!(matches!(
            decide_text(&[
                "release-package",
                "--discovery-reference",
                "--output",
                ".tmp/discovery-reference"
            ]),
            Decision::DiscoveryReferencePackage { output: Some(path) } if path == ".tmp/discovery-reference"
        ));
        assert!(matches!(
            decide_text(&["release-package", "--discovery-reference", "--allow-dirty"]),
            Decision::Unsupported(message) if message.contains("do not accept --allow-dirty")
        ));
        assert!(matches!(
            decide_text(&["release-package", "--allow-dirty", "--discovery-reference"]),
            Decision::Unsupported(message) if message.contains("do not accept --allow-dirty")
        ));
        assert!(matches!(
            decide_text(&["release-package", "--discovery-reference", "--output"]),
            Decision::Unsupported(message) if message.contains("require --output <dir>")
        ));
        assert!(matches!(
            decide_text(&["release-package", "--reference", "--output", "dist"]),
            Decision::ReferencePackage { output: Some(path) } if path == "dist"
        ));
        assert!(matches!(
            decide_text(&["release-package", "--omp-reference", "--output", "dist"]),
            Decision::OmpReferencePackage { output: Some(path) } if path == "dist"
        ));
        assert!(matches!(
            decide_text(&["release-package", "--output", "dist"]),
            Decision::ReleasePackage { output: Some(path), allow_dirty: false } if path == "dist"
        ));
    }

    #[test]
    fn planner_reference_package_routes_to_separate_path() {
        assert!(matches!(
            decide_text(&["release-package", "--planner-reference"]),
            Decision::PlannerReferencePackage { output: None }
        ));
        assert!(matches!(
            decide_text(&[
                "release-package",
                "--planner-reference",
                "--output",
                ".tmp/planner-reference"
            ]),
            Decision::PlannerReferencePackage { output: Some(path) } if path == ".tmp/planner-reference"
        ));
        assert!(matches!(
            decide_text(&["release-package", "--planner-reference", "--allow-dirty"]),
            Decision::Unsupported(message) if message.contains("do not accept --allow-dirty")
        ));
        assert!(matches!(
            decide_text(&["release-package", "--allow-dirty", "--planner-reference"]),
            Decision::Unsupported(message) if message.contains("do not accept --allow-dirty")
        ));
        assert!(matches!(
            decide_text(&["release-package", "--planner-reference", "--output"]),
            Decision::Unsupported(message) if message.contains("require --output <dir>")
        ));
        assert!(matches!(
            decide_text(&["release-package", "--planner-reference", "--output", ""]),
            Decision::Unsupported(message) if message.contains("require --output <dir>")
        ));
        assert!(matches!(
            decide_text(&["release-package", "--reference", "--output", "dist"]),
            Decision::ReferencePackage { output: Some(path) } if path == "dist"
        ));
        assert!(matches!(
            decide_text(&["release-package", "--omp-reference", "--output", "dist"]),
            Decision::OmpReferencePackage { output: Some(path) } if path == "dist"
        ));
        assert!(matches!(
            decide_text(&["release-package", "--discovery-reference", "--output", "dist"]),
            Decision::DiscoveryReferencePackage { output: Some(path) } if path == "dist"
        ));
    }

    #[test]
    fn verification_reference_package_routes_to_separate_path() {
        assert!(matches!(
            decide_text(&["release-package", "--verification-reference"]),
            Decision::VerificationReferencePackage { output: None }
        ));
        assert!(matches!(
            decide_text(&[
                "release-package",
                "--verification-reference",
                "--output",
                ".tmp/verification-package-smoke"
            ]),
            Decision::VerificationReferencePackage { output: Some(path) }
                if path == ".tmp/verification-package-smoke"
        ));
        assert!(matches!(
            decide_text(&[
                "release-package",
                "--verification-reference",
                "--allow-dirty"
            ]),
            Decision::Unsupported(message) if message.contains("do not accept --allow-dirty")
        ));
        assert!(matches!(
            decide_text(&[
                "release-package",
                "--allow-dirty",
                "--verification-reference"
            ]),
            Decision::Unsupported(message) if message.contains("do not accept --allow-dirty")
        ));
        assert!(matches!(
            decide_text(&["release-package", "--verification-reference", "--output"]),
            Decision::Unsupported(message) if message.contains("require --output <dir>")
        ));
        assert!(matches!(
            decide_text(&[
                "release-package",
                "--verification-reference",
                "--output",
                ""
            ]),
            Decision::Unsupported(message) if message.contains("require --output <dir>")
        ));
        assert!(matches!(
            decide_text(&["release-package", "--planner-reference"]),
            Decision::PlannerReferencePackage { output: None }
        ));
        assert!(matches!(
            decide_text(&["release-package", "--reference", "--output", "dist"]),
            Decision::ReferencePackage { output: Some(path) } if path == "dist"
        ));
        assert!(matches!(
            decide_text(&["release-package", "--omp-reference", "--output", "dist"]),
            Decision::OmpReferencePackage { output: Some(path) } if path == "dist"
        ));
        assert!(matches!(
            decide_text(&["release-package", "--discovery-reference", "--output", "dist"]),
            Decision::DiscoveryReferencePackage { output: Some(path) } if path == "dist"
        ));
        assert!(matches!(
            decide_text(&["release-package", "--output", "dist"]),
            Decision::ReleasePackage { output: Some(path), allow_dirty: false } if path == "dist"
        ));
    }

    #[test]
    fn release_package_stable_arguments_keep_the_existing_route() {
        assert!(matches!(
            decide_text(&["release-package", "--output", "dist"]),
            Decision::ReleasePackage {
                output: Some(path),
                allow_dirty: false
            } if path == "dist"
        ));
        assert!(matches!(
            decide_text(&["release-package", "--allow-dirty"]),
            Decision::ReleasePackage {
                output: None,
                allow_dirty: true
            }
        ));
    }
}
