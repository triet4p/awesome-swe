//! Argument scanning for compilation database entries: splitting
//! `command` strings and reducing one entry's argv to its effective
//! compile arguments, defines, include paths, and config signature.

use std::path::Path;

use crate::cpp_compile_db::{
    CppCompileDbError, CppCompileDbStatus, IncludeKind, IncludePath, resolve_against,
};

/// Split a `command` string into argv. Double-quoted spans keep
/// their spaces; a backslash escapes a following space, tab, or
/// quote (the spellings generators emit for paths with spaces)
/// and is otherwise literal, so Windows path separators survive.
/// An unbalanced quote is malformed.
pub(crate) fn split_command(
    command: &str,
    entry_index: usize,
) -> Result<Vec<String>, CppCompileDbError> {
    let malformed =
        |reason: &str| CppCompileDbError::malformed(Some(entry_index), reason.to_string());
    let mut argv: Vec<String> = Vec::new();
    let mut token = String::new();
    let mut has_token = false;
    let mut in_quotes = false;
    let mut chars = command.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            '\\' => {
                has_token = true;
                match chars.peek() {
                    Some(' ' | '\t' | '"') => {
                        token.push(chars.next().expect("peeked char"));
                    }
                    _ => token.push('\\'),
                }
            }
            ' ' | '\t' | '\n' | '\r' if !in_quotes => {
                if has_token {
                    argv.push(std::mem::take(&mut token));
                    has_token = false;
                }
            }
            _ => {
                has_token = true;
                token.push(ch);
            }
        }
    }
    if in_quotes {
        return Err(malformed("command string has an unbalanced quote"));
    }
    if has_token {
        argv.push(token);
    }
    if argv.is_empty() {
        return Err(malformed("command string is empty"));
    }
    Ok(argv)
}

pub(crate) struct ArgumentScan {
    pub(crate) arguments: Vec<String>,
    pub(crate) defines: Vec<(String, String)>,
    pub(crate) include_paths: Vec<IncludePath>,
    pub(crate) standard: Option<String>,
    pub(crate) config_signature: String,
}

/// Flags that take the following token as a value but are preserved
/// opaquely: their values are not positional inputs and not
/// interpreted by this loader.
const VALUE_FLAGS: &[&str] = &[
    "-include",
    "-imacros",
    "-iprefix",
    "-iwithprefix",
    "-iwithprefixbefore",
    "-internal-isystem",
    "-internal-externc-isystem",
    "-isysroot",
    "--sysroot",
    "-Xpreprocessor",
    "-Xclang",
    "-Xassembler",
    "-Xlinker",
    "-target",
    "--target",
    "-arch",
    "-dependency-file",
];

fn source_extension(token: &str) -> bool {
    Path::new(token)
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|ext| {
            matches!(
                ext.as_str(),
                "c" | "cc" | "cpp" | "cxx" | "c++" | "i" | "ii" | "s"
            )
        })
}

fn joined_include(arg: &str) -> Option<(IncludeKind, &str)> {
    for (prefix, kind) in [
        ("-isystem", IncludeKind::System),
        ("-iquote", IncludeKind::Quote),
        ("-idirafter", IncludeKind::After),
    ] {
        if let Some(rest) = arg.strip_prefix(prefix) {
            let rest = rest.strip_prefix('=').unwrap_or(rest);
            if !rest.is_empty() {
                return Some((kind, rest));
            }
        }
    }
    let rest = arg.strip_prefix("-I")?;
    if rest.is_empty() || rest.starts_with('-') {
        return None;
    }
    Some((IncludeKind::Include, rest.strip_prefix('=').unwrap_or(rest)))
}

fn is_joined_output(arg: &str, output: Option<&str>, directory: &Path) -> bool {
    if arg == "-o" || !arg.starts_with("-o") || arg.starts_with("--") {
        return false;
    }
    let rest = &arg[2..];
    if rest.is_empty() {
        return false;
    }
    match output {
        Some(output) => {
            rest == output
                || resolve_against(directory, Path::new(rest))
                    == resolve_against(directory, Path::new(output))
        }
        None => rest.ends_with(".o") || rest.ends_with(".obj"),
    }
}

fn parse_define(
    value: &str,
    entry_index_err: &dyn Fn(String) -> CppCompileDbError,
) -> Result<(String, String), CppCompileDbError> {
    let (name, def_value) = match value.split_once('=') {
        Some((name, def_value)) => (name, def_value.to_string()),
        None => (value, "1".to_string()),
    };
    let valid = !name.is_empty()
        && name
            .chars()
            .enumerate()
            .all(|(i, c)| c.is_ascii_alphabetic() || c == '_' || (i > 0 && c.is_ascii_digit()));
    if !valid {
        return Err(entry_index_err(format!(
            "entry define {value:?} is not a valid macro name"
        )));
    }
    Ok((name.to_string(), def_value))
}

pub(crate) fn scan_arguments(
    argv: &[String],
    source_token: usize,
    directory: &Path,
    output: Option<&str>,
) -> Result<ArgumentScan, CppCompileDbError> {
    let unsupported =
        |reason: String| CppCompileDbError::new(CppCompileDbStatus::UnsupportedEntry, None, reason);
    let malformed = |reason: String| CppCompileDbError::malformed(None, reason);

    let mut arguments: Vec<String> = Vec::new();
    let mut signature: Vec<String> = vec![directory.display().to_string()];
    let mut defines: Vec<(String, String)> = Vec::new();
    let mut include_paths: Vec<IncludePath> = Vec::new();
    let mut standard: Option<String> = None;

    let record_define = |value: &str,
                         defines: &mut Vec<(String, String)>,
                         signature: &mut Vec<String>|
     -> Result<(), CppCompileDbError> {
        let (name, def_value) = parse_define(value, &|reason| unsupported(reason))?;
        signature.push(format!("-D{name}={def_value}"));
        defines.push((name, def_value));
        Ok(())
    };
    let record_include = |kind: IncludeKind,
                          value: &str,
                          include_paths: &mut Vec<IncludePath>,
                          signature: &mut Vec<String>| {
        let resolved = resolve_against(
            directory,
            Path::new(value.strip_prefix('=').unwrap_or(value)),
        );
        signature.push(format!("{}:{}", kind.as_str(), resolved.display()));
        include_paths.push(IncludePath {
            path: resolved,
            kind,
        });
    };

    let mut index = 1usize;
    while index < argv.len() {
        if index == source_token {
            index += 1;
            continue;
        }
        let arg = argv[index].clone();
        let next = |index: usize| -> Result<String, CppCompileDbError> {
            argv.get(index + 1)
                .cloned()
                .ok_or_else(|| malformed(format!("flag {arg:?} is missing its value")))
        };

        // Spellings a downstream extraction must not replay: they
        // write files or select compile mode rather than describe
        // the translation unit's configuration.
        if arg == "-c" || arg == "-MD" || arg == "-MMD" {
            index += 1;
            continue;
        }
        if arg == "-o" {
            let _ = next(index)?;
            index += 2;
            continue;
        }
        if is_joined_output(&arg, output, directory) {
            index += 1;
            continue;
        }
        if matches!(arg.as_str(), "-MT" | "-MF" | "-MQ") {
            let _ = next(index)?;
            index += 2;
            continue;
        }
        if ["-MT", "-MF", "-MQ"]
            .iter()
            .any(|p| arg.len() > 3 && arg.starts_with(p))
        {
            index += 1;
            continue;
        }

        if arg == "-D" {
            let value = next(index)?;
            arguments.push(arg.clone());
            arguments.push(value.clone());
            record_define(&value, &mut defines, &mut signature)?;
            index += 2;
            continue;
        }
        if let Some(rest) = arg.strip_prefix("-D")
            && !rest.is_empty()
        {
            record_define(rest, &mut defines, &mut signature)?;
            arguments.push(arg.clone());
            index += 1;
            continue;
        }

        if matches!(arg.as_str(), "-I" | "-isystem" | "-iquote" | "-idirafter") {
            let kind = match arg.as_str() {
                "-I" => IncludeKind::Include,
                "-isystem" => IncludeKind::System,
                "-iquote" => IncludeKind::Quote,
                _ => IncludeKind::After,
            };
            let value = next(index)?;
            arguments.push(arg.clone());
            arguments.push(value.clone());
            record_include(kind, &value, &mut include_paths, &mut signature);
            index += 2;
            continue;
        }
        if let Some((kind, value)) = joined_include(&arg) {
            let value = value.to_string();
            record_include(kind, &value, &mut include_paths, &mut signature);
            arguments.push(arg.clone());
            index += 1;
            continue;
        }

        if let Some(value) = arg.strip_prefix("-std=") {
            if value.is_empty() {
                return Err(malformed("flag \"-std=\" has an empty value".to_string()));
            }
            standard = Some(value.to_string());
            arguments.push(arg.clone());
            signature.push(arg);
            index += 1;
            continue;
        }
        if arg == "-std" {
            let value = next(index)?;
            standard = Some(value.clone());
            arguments.push(arg.clone());
            arguments.push(value.clone());
            signature.push(format!("-std={value}"));
            index += 2;
            continue;
        }

        if VALUE_FLAGS.contains(&arg.as_str()) {
            let value = next(index)?;
            signature.push(arg.clone());
            signature.push(value.clone());
            arguments.push(arg);
            arguments.push(value);
            index += 2;
            continue;
        }

        // A database entry describes one compile argv, never a
        // shell pipeline: bare shell operators would only acquire
        // meaning if a consumer rejoined the arguments into a
        // command line, so refuse them outright.
        if matches!(
            arg.as_str(),
            ";" | "&&" | "||" | "|" | ">" | ">>" | "<" | "`"
        ) {
            return Err(unsupported(format!(
                "entry command carries the shell operator {arg:?}"
            )));
        }
        if !arg.starts_with('-') && source_extension(&arg) {
            return Err(unsupported(format!(
                "entry command carries an additional input file {arg:?}"
            )));
        }
        signature.push(arg.clone());
        arguments.push(arg);
        index += 1;
    }

    Ok(ArgumentScan {
        arguments,
        defines,
        include_paths,
        standard,
        config_signature: signature.join("\u{1f}"),
    })
}
