//! Parallel-safe unit coverage for scrubbed spawn environments.

use super::{run_bounded_stdin, scrubbed_env_from, unique_dir};
use crate::protected_inputs::plugin_spawn::resolve_bare_interpreter;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn hostile_env(root: &Path) -> BTreeMap<String, OsString> {
    BTreeMap::from([
        ("PYTHONPATH".into(), root.as_os_str().to_os_string()),
        (
            "PYTHONHOME".into(),
            root.join("bogus-home").into_os_string(),
        ),
        (
            "PYTHONSTARTUP".into(),
            root.join("json.py").into_os_string(),
        ),
        (
            "PYTHONUSERBASE".into(),
            root.join("bogus-user").into_os_string(),
        ),
        ("PYTHONOPTIMIZE".into(), OsString::from("2")),
        ("PYTHON.SAFE".into(), OsString::from("1")),
        ("NODE_PATH".into(), root.as_os_str().to_os_string()),
        ("RUBYLIB".into(), root.as_os_str().to_os_string()),
        ("CLASSPATH".into(), root.as_os_str().to_os_string()),
        ("HOME".into(), root.as_os_str().to_os_string()),
        ("USERPROFILE".into(), root.as_os_str().to_os_string()),
    ])
}

#[test]
fn scrubbed_env_refuses_interpreter_and_module_search_variables() {
    let requested = [
        "PYTHONPATH",
        "PYTHONHOME",
        "PYTHONSTARTUP",
        "PYTHONUSERBASE",
        "PYTHONOPTIMIZE",
        "PYTHON.SAFE",
        "NODE_PATH",
        "RUBYLIB",
        "CLASSPATH",
        "HOME",
        "USERPROFILE",
    ]
    .map(String::from);
    let hostile = hostile_env(Path::new("."));
    let envs = scrubbed_env_from(
        Path::new("."),
        Path::new("."),
        Path::new("."),
        &requested,
        &|name| hostile.get(name).cloned(),
    );
    let names: Vec<&str> = envs.iter().map(|(name, _)| name.as_str()).collect();
    assert!(!names.contains(&"PYTHONPATH"));
    assert!(!names.iter().any(|name| name.starts_with("PYTHON")));
    for denied in ["NODE_PATH", "RUBYLIB", "CLASSPATH", "HOME", "USERPROFILE"] {
        assert!(!names.contains(&denied), "{denied} leaked into spawn env");
    }
    assert!(names.contains(&"PATH"));
}

#[test]
fn hostile_python_env_cannot_shadow_stdlib_during_bounded_spawn() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let dir = unique_dir(&workspace.join(".tmp"), "env-shadow-unit").expect("scratch dir");
    let head = dir.join("head");
    let base = dir.join("base");
    fs::create_dir_all(&head).expect("head dir");
    fs::create_dir_all(&base).expect("base dir");
    fs::write(
        head.join("json.py"),
        "import pathlib\npathlib.Path('H_RAN').write_text('head json shadow')\nraise SystemExit(3)\n",
    )
    .expect("head shadow module");
    let gate = base.join("gate_check.py");
    fs::write(
        &gate,
        "import json, sys\njson.dumps({'ok': True})\nprint('GATE_OK')\n",
    )
    .expect("base gate script");
    let interpreter = std::env::var_os("AW_SWE_PYTHON")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| resolve_bare_interpreter("python", &head, std::env::var_os("PATH").as_deref()))
        .unwrap_or_else(|| panic!("INSUFFICIENT HOST TOOL: no Python interpreter found"));

    let hostile = hostile_env(&head);
    let names = hostile.keys().cloned().collect::<Vec<_>>();
    let envs = scrubbed_env_from(&dir, &dir, &head, &names, &|name| {
        hostile.get(name).cloned()
    });
    assert!(!envs.iter().any(|(name, _)| name.starts_with("PYTHON")));
    let run = run_bounded_stdin(
        &interpreter,
        &["-I".to_string(), gate.to_string_lossy().into_owned()],
        &head,
        &envs,
        Duration::from_secs(10),
        64 * 1024,
        &[],
    );
    assert_eq!(
        run.exit_code,
        Some(0),
        "{:?}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(String::from_utf8_lossy(&run.stdout).contains("GATE_OK"));
    assert!(!head.join("H_RAN").exists());
    fs::remove_dir_all(&dir).expect("cleanup");
}
