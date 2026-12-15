use super::*;
use serde_json::{Value, json};
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn exe_name(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_string()
    }
}

fn p(path: &Path) -> String {
    path.display().to_string()
}

fn canonical_clean(path: &Path) -> PathBuf {
    strip_verbatim(fs::canonicalize(path).expect("path canonicalizes"))
}

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|dur| dur.as_nanos())
        .unwrap_or(0);
    for _ in 0..100 {
        let counter = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "aw-swe-cpp-compile-db-test-{label}-{}-{counter}-{nanos}",
            std::process::id()
        ));
        match fs::create_dir(&dir) {
            Ok(()) => return dir,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => panic!("could not create test dir {}: {err}", dir.display()),
        }
    }
    panic!("could not create a unique test dir for {label}");
}

struct Fixture {
    root: PathBuf,
    source_root: PathBuf,
    build_dir: PathBuf,
    clang: PathBuf,
    clangxx: PathBuf,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let root = unique_temp_dir(label);
        let source_root = root.join("src");
        let build_dir = root.join("build");
        let fixture = Self {
            clang: root.join("fake-bin").join(exe_name("clang")),
            clangxx: root.join("fake-bin").join(exe_name("clang++")),
            root,
            source_root,
            build_dir,
        };
        for dir in [
            fixture.source_root.join("inc_a"),
            fixture.source_root.join("inc_b"),
            fixture.build_dir.join("debug"),
            fixture.build_dir.join("release"),
            fixture.root.join("fake-bin"),
            fixture.root.join("outside"),
        ] {
            fs::create_dir_all(&dir).expect("fixture dir");
        }
        fs::write(fixture.source_root.join("main.cpp"), "// main unit\n").expect("main.cpp");
        fs::write(fixture.source_root.join("other.cpp"), "// other unit\n").expect("other.cpp");
        fs::write(
            fixture.root.join("outside").join("external.cpp"),
            "// outside the source root\n",
        )
        .expect("external.cpp");
        fixture
    }

    fn main_cpp(&self) -> PathBuf {
        self.source_root.join("main.cpp")
    }

    fn other_cpp(&self) -> PathBuf {
        self.source_root.join("other.cpp")
    }

    fn db_path(&self) -> PathBuf {
        self.build_dir.join("compile_commands.json")
    }

    fn expectation(&self) -> CppCompileDbExpectation {
        CppCompileDbExpectation {
            database_path: self.db_path(),
            build_dir: self.build_dir.clone(),
            source_root: self.source_root.clone(),
        }
    }

    fn write_db(&self, value: &Value) {
        self.write_db_text(&serde_json::to_string_pretty(value).expect("db serializes"));
    }

    fn write_db_text(&self, text: &str) {
        fs::write(self.db_path(), text).expect("db written");
    }

    fn load(&self) -> Result<CppCompileDatabase, CppCompileDbError> {
        load_with_compilers(&self.expectation(), &self.clang, &self.clangxx)
    }
}

fn arguments_entry(directory: &str, file: &str, argv: Vec<Value>) -> Value {
    json!({ "directory": directory, "file": file, "arguments": argv })
}

#[test]
fn loads_command_and_arguments_entries_with_relative_paths() {
    let fixture = Fixture::new("load");
    let debug_dir = fixture.build_dir.join("debug");
    let main_abs = p(&fixture.main_cpp());
    let command = format!(
        "\"{}\" -I../../src/inc_b -DLEVEL -c ../../src/other.cpp",
        p(&fixture.clangxx)
    );
    fixture.write_db(&json!([
        arguments_entry(
            &p(&debug_dir),
            &main_abs,
            vec![
                json!(p(&fixture.clangxx)),
                json!("-I"),
                json!("inc_a"),
                json!("-DLEVEL=1"),
                json!("-std=c++20"),
                json!("-c"),
                json!(main_abs),
                json!("-o"),
                json!("main.o"),
            ],
        ),
        json!({
            "directory": "debug",
            "file": "../../src/other.cpp",
            "command": command,
        }),
        arguments_entry(
            &p(&fixture.build_dir),
            &p(&fixture.other_cpp()),
            vec![
                json!(p(&fixture.clang)),
                json!("-c"),
                json!(p(&fixture.other_cpp())),
            ],
        ),
    ]));

    let database = fixture.load().expect("database loads");
    assert_eq!(database.entries().len(), 3);

    let main_ctx = &database.entries()[0];
    assert_eq!(main_ctx.compiler_kind, CppCompilerKind::Clangxx);
    assert_eq!(main_ctx.compiler, fixture.clangxx);
    assert_eq!(main_ctx.source_file, canonical_clean(&fixture.main_cpp()));
    assert_eq!(main_ctx.directory, canonical_clean(&debug_dir));
    assert_eq!(
        main_ctx.defines,
        vec![("LEVEL".to_string(), "1".to_string())]
    );
    assert_eq!(main_ctx.standard.as_deref(), Some("c++20"));
    // Relative includes resolve against the entry directory (build tree here), not source root/cwd.
    assert_eq!(
        main_ctx.include_paths,
        vec![IncludePath {
            path: canonical_clean(&debug_dir).join("inc_a"),
            kind: IncludeKind::Include,
        }]
    );

    assert_eq!(
        main_ctx.arguments,
        vec!["-I", "inc_a", "-DLEVEL=1", "-std=c++20"]
    );
    let downstream = main_ctx.downstream_arguments();
    assert_eq!(downstream.len(), 6);
    assert_eq!(downstream[0], main_ctx.compiler.as_os_str());
    assert_eq!(downstream[5], main_ctx.source_file.as_os_str());

    let other_ctx = &database.entries()[1];
    assert_eq!(other_ctx.source_file, canonical_clean(&fixture.other_cpp()));
    assert_eq!(other_ctx.directory, canonical_clean(&debug_dir));
    assert_eq!(
        other_ctx.defines,
        vec![("LEVEL".to_string(), "1".to_string())]
    );
    assert_eq!(
        other_ctx.include_paths,
        vec![IncludePath {
            path: canonical_clean(&fixture.source_root).join("inc_b"),
            kind: IncludeKind::Include,
        }]
    );
    assert_eq!(database.entries()[2].compiler_kind, CppCompilerKind::Clang);

    assert_eq!(
        database.sources(),
        vec![
            canonical_clean(&fixture.main_cpp()),
            canonical_clean(&fixture.other_cpp())
        ]
    );
    assert_eq!(database.contexts_for_source(&fixture.main_cpp()).len(), 1);
    assert_eq!(
        database.contexts_for_source(Path::new("main.cpp")).len(),
        1,
        "relative query resolves against the source root"
    );
    assert!(
        database
            .contexts_for_source(Path::new("absent.cpp"))
            .is_empty()
    );
}

#[test]
fn multi_entry_tu_keeps_distinct_configurations() {
    let fixture = Fixture::new("multi");
    let main_abs = p(&fixture.main_cpp());
    let release_dir = fixture.build_dir.join("release");
    let debug_entry =
        |argv: Vec<Value>| arguments_entry(&p(&fixture.build_dir.join("debug")), &main_abs, argv);
    let debug_argv = || {
        vec![
            json!(p(&fixture.clangxx)),
            json!("-DROUTE=1"),
            json!("-I../../src/inc_a"),
            json!("-c"),
            json!(main_abs.clone()),
            json!("-o"),
            json!("route_a.o"),
        ]
    };
    fixture.write_db(&json!([
        debug_entry(debug_argv()),
        arguments_entry(
            &p(&release_dir),
            &main_abs,
            vec![
                json!(p(&fixture.clangxx)),
                json!("-DROUTE=2"),
                json!("-isystem"),
                json!("../../src/inc_b"),
                json!("-c"),
                json!(main_abs.clone()),
                json!("-o"),
                json!("route_b.o"),
            ],
        ),
        // An exact repeat shares its signature but is not merged away.
        debug_entry(debug_argv()),
    ]));

    let database = fixture.load().expect("database loads");
    let contexts = database.contexts_for_source(&fixture.main_cpp());
    assert_eq!(contexts.len(), 3);
    assert_eq!(
        contexts[0].defines,
        vec![("ROUTE".to_string(), "1".to_string())]
    );
    assert_eq!(
        contexts[1].defines,
        vec![("ROUTE".to_string(), "2".to_string())]
    );
    assert_eq!(contexts[0].include_paths[0].kind, IncludeKind::Include);
    assert_eq!(contexts[1].include_paths[0].kind, IncludeKind::System);
    assert_ne!(
        contexts[0].include_paths[0].path, contexts[1].include_paths[0].path,
        "configurations search different include trees"
    );
    assert_ne!(contexts[0].config_signature, contexts[1].config_signature);
    assert_eq!(contexts[0].config_signature, contexts[2].config_signature);
    assert_eq!(
        database
            .config_signatures_for_source(&fixture.main_cpp())
            .len(),
        2
    );
    // The difference reaches downstream: the argv handed to the compiler differs.
    let joined = |ctx: &CompileContext| {
        ctx.downstream_arguments()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert!(joined(contexts[0]).contains("-DROUTE=1"));
    assert!(joined(contexts[1]).contains("-DROUTE=2"));
    assert_ne!(joined(contexts[0]), joined(contexts[1]));
}

#[test]
fn missing_and_empty_databases_cannot_pass_as_covered() {
    let fixture = Fixture::new("missing");

    let err = fixture.load().expect_err("absent database rejected");
    assert_eq!(err.status, CppCompileDbStatus::MissingDatabase);

    fixture.write_db(&json!([]));
    let err = fixture.load().expect_err("empty database rejected");
    assert_eq!(err.status, CppCompileDbStatus::EmptyDatabase);
}

#[test]
fn malformed_databases_are_rejected() {
    let fixture = Fixture::new("malformed");
    let main_abs = p(&fixture.main_cpp());
    let good_argv = vec![
        json!(p(&fixture.clangxx)),
        json!("-c"),
        json!(main_abs.clone()),
    ];

    fixture.write_db_text("this is not json");
    assert_eq!(
        fixture.load().expect_err("invalid JSON").status,
        CppCompileDbStatus::Malformed
    );

    for (label, value) in [
        ("not an array", json!({})),
        ("entry not an object", json!([42])),
        (
            "missing file field",
            json!([{ "directory": p(&fixture.build_dir), "arguments": good_argv }]),
        ),
        (
            "missing directory field",
            json!([{ "file": main_abs.clone(), "arguments": good_argv }]),
        ),
        (
            "both command forms",
            json!([{
                "directory": p(&fixture.build_dir),
                "file": main_abs.clone(),
                "command": format!("{} -c {}", p(&fixture.clangxx), main_abs),
                "arguments": good_argv,
            }]),
        ),
        (
            "neither command form",
            json!([{ "directory": p(&fixture.build_dir), "file": main_abs.clone() }]),
        ),
        (
            "empty arguments",
            json!([{ "directory": p(&fixture.build_dir), "file": main_abs.clone(), "arguments": [] }]),
        ),
        (
            "non-string argument",
            json!([arguments_entry(
                &p(&fixture.build_dir),
                &main_abs,
                vec![
                    json!(p(&fixture.clangxx)),
                    json!(3),
                    json!(main_abs.clone())
                ],
            )]),
        ),
        (
            "unbalanced quote",
            json!([{
                "directory": p(&fixture.build_dir),
                "file": main_abs.clone(),
                "command": format!("\"{} -c {}", p(&fixture.clangxx), main_abs),
            }]),
        ),
        (
            "file field absent from command",
            json!([arguments_entry(
                &p(&fixture.build_dir),
                &main_abs,
                vec![
                    json!(p(&fixture.clangxx)),
                    json!("-c"),
                    json!(p(&fixture.other_cpp())),
                ],
            )]),
        ),
    ] {
        fixture.write_db(&value);
        let err = fixture.load().expect_err(label);
        assert_eq!(err.status, CppCompileDbStatus::Malformed, "{label}: {err}");
    }
}

#[test]
fn partial_database_never_returns_usable_entries() {
    let fixture = Fixture::new("partial");
    let main_abs = p(&fixture.main_cpp());
    let good = arguments_entry(
        &p(&fixture.build_dir),
        &main_abs,
        vec![
            json!(p(&fixture.clangxx)),
            json!("-c"),
            json!(main_abs.clone()),
        ],
    );
    let other_compiler = p(&fixture.root.join("elsewhere").join(exe_name("clang++")));
    let unprobed = arguments_entry(
        &p(&fixture.build_dir),
        &main_abs,
        vec![json!(other_compiler), json!("-c"), json!(main_abs.clone())],
    );
    let malformed = json!({ "directory": p(&fixture.build_dir), "arguments": [] });

    fixture.write_db(&json!([good.clone(), unprobed]));
    let err = fixture.load().expect_err("one bad entry fails the load");
    assert_eq!(err.status, CppCompileDbStatus::UnsupportedEntry);
    assert_eq!(err.entry_index, Some(1));

    fixture.write_db(&json!([good, malformed]));
    let err = fixture
        .load()
        .expect_err("one malformed entry fails the load");
    assert_eq!(err.status, CppCompileDbStatus::Malformed);
    assert_eq!(err.entry_index, Some(1));
}

#[test]
fn unprobed_compilers_and_hidden_flags_are_rejected() {
    let fixture = Fixture::new("boundary");
    let main_abs = p(&fixture.main_cpp());
    let cases: Vec<(&str, Vec<Value>)> = vec![
        (
            "another installation's clang++",
            vec![
                json!(p(&fixture.root.join("elsewhere").join(exe_name("clang++")))),
                json!("-c"),
                json!(main_abs.clone()),
            ],
        ),
        (
            "relative compiler name",
            vec![json!("clang++"), json!("-c"), json!(main_abs.clone())],
        ),
        (
            "a different compiler entirely",
            vec![
                json!(p(&fixture.root.join("fake-bin").join(exe_name("gcc")))),
                json!("-c"),
                json!(main_abs.clone()),
            ],
        ),
        (
            "a wrapper in front of the probed compiler",
            vec![
                json!(p(&fixture.root.join("fake-bin").join(exe_name("ccache")))),
                json!(p(&fixture.clangxx)),
                json!("-c"),
                json!(main_abs.clone()),
            ],
        ),
        (
            "response file hiding flags",
            vec![
                json!(p(&fixture.clangxx)),
                json!("@flags.rsp"),
                json!("-c"),
                json!(main_abs.clone()),
            ],
        ),
        (
            "shell operator smuggled into the entry",
            vec![
                json!(p(&fixture.clangxx)),
                json!("-c"),
                json!(main_abs.clone()),
                json!(";"),
                json!("x"),
            ],
        ),
        (
            "internal driver invocation",
            vec![
                json!(p(&fixture.clangxx)),
                json!("-cc1"),
                json!("-c"),
                json!(main_abs.clone()),
            ],
        ),
    ];
    for (label, argv) in cases {
        fixture.write_db(&json!([arguments_entry(
            &p(&fixture.build_dir),
            &main_abs,
            argv
        )]));
        let err = fixture.load().expect_err(label);
        assert_eq!(
            err.status,
            CppCompileDbStatus::UnsupportedEntry,
            "{label}: {err}"
        );
        assert_eq!(err.entry_index, Some(0), "{label}");
    }
}

#[test]
fn wrong_tree_and_stale_entries_are_rejected() {
    let fixture = Fixture::new("tree");
    let main_abs = p(&fixture.main_cpp());
    let good_argv = |source: &str| vec![json!(p(&fixture.clangxx)), json!("-c"), json!(source)];

    // Database in a different directory than the expected build tree.
    fixture.write_db(&json!([arguments_entry(
        &p(&fixture.build_dir),
        &main_abs,
        good_argv(&main_abs),
    )]));
    let mut expectation = fixture.expectation();
    fs::create_dir_all(fixture.root.join("other-build")).expect("other build dir");
    expectation.build_dir = fixture.root.join("other-build");
    let err = load_with_compilers(&expectation, &fixture.clang, &fixture.clangxx)
        .expect_err("database in the wrong build tree rejected");
    assert_eq!(err.status, CppCompileDbStatus::WrongTree);

    fixture.write_db(&json!([arguments_entry(
        &p(&fixture.root.join("outside")),
        &main_abs,
        good_argv(&main_abs),
    )]));
    let err = fixture
        .load()
        .expect_err("entry directory outside the trees rejected");
    assert_eq!(err.status, CppCompileDbStatus::WrongTree);
    assert_eq!(err.entry_index, Some(0));

    // The source exists but belongs to another source tree.
    let external = p(&fixture.root.join("outside").join("external.cpp"));
    fixture.write_db(&json!([arguments_entry(
        &p(&fixture.build_dir),
        &external,
        good_argv(&external),
    )]));
    let err = fixture
        .load()
        .expect_err("source outside the root rejected");
    assert_eq!(err.status, CppCompileDbStatus::WrongTree);

    let ghost = p(&fixture.source_root.join("ghost.cpp"));
    fixture.write_db(&json!([arguments_entry(
        &p(&fixture.build_dir),
        &ghost,
        good_argv(&ghost),
    )]));
    let err = fixture.load().expect_err("stale source rejected");
    assert_eq!(err.status, CppCompileDbStatus::StaleSource);
    assert_eq!(err.entry_index, Some(0));
}

#[test]
fn command_splitting_handles_quoted_paths() {
    let argv = split_command(
        "\".\\a b\\clang++.exe\" -DMSG=\"hello world\" -Iinc\\ dir -DPLAIN=1",
        0,
    )
    .expect("command splits");
    assert_eq!(
        argv,
        vec![
            ".\\a b\\clang++.exe",
            "-DMSG=hello world",
            "-Iinc dir",
            "-DPLAIN=1",
        ]
    );
    let argv = split_command("clang++ -DEMPTY=\"\" -c main.cpp", 0).expect("command splits");
    assert_eq!(argv, vec!["clang++", "-DEMPTY=", "-c", "main.cpp"]);
}

#[test]
fn include_define_and_standard_spellings_parse() {
    let fixture = Fixture::new("spellings");
    let main_abs = p(&fixture.main_cpp());
    let system_abs = fixture.root.join("sysroot").join("include");
    let build_canon = canonical_clean(&fixture.build_dir);
    fixture.write_db(&json!([arguments_entry(
        &p(&fixture.build_dir),
        &main_abs,
        vec![
            json!(p(&fixture.clangxx)),
            json!("-isystem"),
            json!(p(&system_abs)),
            json!("-iquoteinc_q"),
            json!("-idirafter=inc_after"),
            json!("-I=inc_eq"),
            json!("-DFOO"),
            json!("-DBAR="),
            json!("-DBAZ=3"),
            json!("-std"),
            json!("c++17"),
            json!("-include"),
            json!("forced.h"),
            json!(main_abs.clone()),
            json!("-oextra.o"),
        ],
    )]));

    let database = fixture.load().expect("database loads");
    let ctx = &database.entries()[0];
    assert_eq!(
        ctx.defines,
        vec![
            ("FOO".to_string(), "1".to_string()),
            ("BAR".to_string(), String::new()),
            ("BAZ".to_string(), "3".to_string()),
        ]
    );
    assert_eq!(
        ctx.include_paths,
        vec![
            IncludePath {
                path: lexical_normalize(system_abs.clone()),
                kind: IncludeKind::System,
            },
            IncludePath {
                path: build_canon.join("inc_q"),
                kind: IncludeKind::Quote,
            },
            IncludePath {
                path: build_canon.join("inc_after"),
                kind: IncludeKind::After,
            },
            IncludePath {
                path: build_canon.join("inc_eq"),
                kind: IncludeKind::Include,
            },
        ]
    );
    assert_eq!(ctx.standard.as_deref(), Some("c++17"));
    // Forced include and standard survive; the joined output spelling does not.
    assert!(
        ctx.arguments
            .windows(2)
            .any(|w| w == ["-include", "forced.h"])
    );
    assert!(!ctx.arguments.iter().any(|a| a == "-oextra.o"));

    fixture.write_db(&json!([arguments_entry(
        &p(&fixture.build_dir),
        &main_abs,
        vec![
            json!(p(&fixture.clangxx)),
            json!("-c"),
            json!(main_abs.clone()),
            json!(p(&fixture.other_cpp())),
        ],
    )]));
    let err = fixture
        .load()
        .expect_err("two inputs in one entry rejected");
    assert_eq!(err.status, CppCompileDbStatus::UnsupportedEntry);
}

fn real_home(var: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .expect("real C++ test homes must be set")
}

#[test]
fn probed_toolchain_loads_database_and_configs_drive_preprocessing() {
    use std::process::Command;

    let pin = crate::cpp_toolchain::embedded_pin().expect("embedded pin parses");
    let toolchain = crate::cpp_toolchain::CppToolchain::resolve_with(
        &pin,
        Some(&real_home("LLVM_HOME")),
        Some(&real_home("CMAKE_HOME")),
        Some(&real_home("NINJA_HOME")),
        &[],
    )
    .expect("pinned toolchain resolves");

    let root = unique_temp_dir("real");
    let source_root = root.join("src");
    let build_dir = root.join("build");
    for dir in [
        source_root.join("inc_a"),
        source_root.join("inc_b"),
        build_dir.join("debug"),
        build_dir.join("release"),
    ] {
        fs::create_dir_all(&dir).expect("real fixture dir");
    }
    fs::write(
        source_root.join("main.cpp"),
        "#ifdef USE_A\n#include \"route.h\"\n#else\n#include \"route.h\"\n#endif\n",
    )
    .expect("main.cpp");
    fs::write(
        source_root.join("inc_a").join("route.h"),
        "#define ROUTE_MARKER 111\n",
    )
    .expect("route a");
    fs::write(
        source_root.join("inc_b").join("route.h"),
        "#define ROUTE_MARKER 222\n",
    )
    .expect("route b");
    let main_abs = p(&source_root.join("main.cpp"));
    let compiler = p(toolchain.clangxx_executable());
    let db_text = |compiler: &str| {
        serde_json::to_string(&json!([
            {
                "directory": p(&build_dir.join("debug")),
                "file": main_abs.clone(),
                "arguments": [
                    compiler,
                    "-DUSE_A=1",
                    "-I",
                    p(&source_root.join("inc_a")),
                    "-c",
                    main_abs.clone(),
                    "-o",
                    "route_a.o",
                ],
            },
            {
                "directory": p(&build_dir.join("release")),
                "file": main_abs.clone(),
                "arguments": [
                    compiler,
                    "-I",
                    p(&source_root.join("inc_b")),
                    "-c",
                    main_abs.clone(),
                    "-o",
                    "route_b.o",
                ],
            },
        ]))
        .expect("db text")
    };
    let db_path = build_dir.join("compile_commands.json");
    fs::write(&db_path, db_text(&compiler)).expect("db written");
    let expectation = CppCompileDbExpectation {
        database_path: db_path.clone(),
        build_dir: build_dir.clone(),
        source_root: source_root.clone(),
    };

    let database = load_compile_database(&toolchain, &expectation).expect("database loads");
    let contexts = database.contexts_for_source(&source_root.join("main.cpp"));
    assert_eq!(contexts.len(), 2);

    // The same database naming any other clang++ is outside the probed boundary.
    let other_compiler = p(&root.join("elsewhere").join(exe_name("clang++")));
    fs::write(&db_path, db_text(&other_compiler)).expect("db rewritten");
    let err = load_compile_database(&toolchain, &expectation)
        .expect_err("unprobed compiler rejected through the public loader");
    assert_eq!(err.status, CppCompileDbStatus::UnsupportedEntry);
    assert_eq!(err.entry_index, Some(0));

    fs::write(&db_path, db_text(&compiler)).expect("db restored");
    let database = load_compile_database(&toolchain, &expectation).expect("database reloads");
    let contexts = database.contexts_for_source(&source_root.join("main.cpp"));
    let markers: Vec<String> = contexts
        .iter()
        .map(|ctx| {
            let mut argv = ctx.downstream_arguments();
            argv.insert(1, OsString::from("-E"));
            argv.insert(2, OsString::from("-dM"));
            let output = Command::new(&argv[0])
                .args(&argv[1..])
                .output()
                .expect("probed compiler spawns");
            assert!(
                output.status.success(),
                "preprocess succeeds: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).into_owned()
        })
        .collect();
    assert!(
        markers[0].contains("#define ROUTE_MARKER 111"),
        "debug config"
    );
    assert!(
        markers[1].contains("#define ROUTE_MARKER 222"),
        "release config"
    );
}
