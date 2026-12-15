//! Compilation database loading against a probed toolchain.
//!
//! A trusted recipe supplies three facts this module never guesses
//! from the database itself: where the database file lives, the
//! build directory it was generated in, and the source root of the
//! snapshot it describes. The database text is data, not authority:
//! an entry is accepted only when its compiler is the exact
//! executable the toolchain probe verified, its working directory
//! and source file resolve inside the expected build tree and
//! source root, and the source file exists in this snapshot. A
//! database from another build tree, a stale database naming files
//! this snapshot does not have, or a database with even one
//! malformed or unsupported entry fails as a whole, so a partially
//! usable database can never be mistaken for full coverage.
//!
//! Each accepted entry becomes one [`CompileContext`]: the resolved
//! source file and working directory, the probed compiler, and the
//! effective arguments with the input/output and dependency
//! generation spellings a downstream extraction run must not
//! replay removed. Entries for one translation unit under different
//! configurations stay separate contexts, each carrying its parsed
//! defines, resolved include search paths, language standard, and a
//! config signature over the effective flags, so flag differences
//! reach downstream consumers instead of being flattened away.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::cpp_compile_db_scan::{scan_arguments, split_command};
use crate::cpp_toolchain::CppToolchain;

/// Outcome kinds of compilation database loading. Every variant is
/// a required-incomplete signal for the caller: loading returns no
/// database at all rather than a partial or empty one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CppCompileDbStatus {
    /// The database file does not exist at the supplied path.
    MissingDatabase,
    /// The JSON is not a well-formed compilation database.
    Malformed,
    /// An entry names a compiler or spelling this loader cannot
    /// bind to the probed toolchain boundary.
    UnsupportedEntry,
    /// The database, an entry directory, or a source file belongs
    /// to a different build tree or source root than expected.
    WrongTree,
    /// An entry names a source file absent from this snapshot.
    StaleSource,
    /// The database is a valid but empty array.
    EmptyDatabase,
    /// The database or an expected root could not be read.
    IoFailed,
}

impl CppCompileDbStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MissingDatabase => "missing_database",
            Self::Malformed => "malformed",
            Self::UnsupportedEntry => "unsupported_entry",
            Self::WrongTree => "wrong_tree",
            Self::StaleSource => "stale_source",
            Self::EmptyDatabase => "empty_database",
            Self::IoFailed => "io_failed",
        }
    }
}

/// Why database loading failed. `entry_index` names the offending
/// array element when one can be named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppCompileDbError {
    pub status: CppCompileDbStatus,
    pub entry_index: Option<usize>,
    pub reason: String,
}

impl CppCompileDbError {
    pub(crate) fn new(
        status: CppCompileDbStatus,
        entry_index: Option<usize>,
        reason: String,
    ) -> Self {
        Self {
            status,
            entry_index,
            reason,
        }
    }

    pub(crate) fn malformed(entry_index: Option<usize>, reason: String) -> Self {
        Self::new(CppCompileDbStatus::Malformed, entry_index, reason)
    }
}

impl std::fmt::Display for CppCompileDbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.status.as_str(), self.reason)
    }
}

impl std::error::Error for CppCompileDbError {}

/// The snapshot facts a trusted recipe supplies: the database path,
/// the build directory it was generated in, and the source root its
/// entries describe. Paths are expected to be absolute; relative
/// roots are resolved once against the process working directory
/// by canonicalization, never per entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppCompileDbExpectation {
    pub database_path: PathBuf,
    pub build_dir: PathBuf,
    pub source_root: PathBuf,
}

/// Which probed compiler driver an entry uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CppCompilerKind {
    Clang,
    Clangxx,
}

impl CppCompilerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Clang => "clang",
            Self::Clangxx => "clang++",
        }
    }
}

/// How an include search path was spelled in the entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IncludeKind {
    /// `-I`: searched for both quoted and angle includes.
    Include,
    /// `-isystem`: searched after system paths, angle includes.
    System,
    /// `-iquote`: searched for quoted includes only.
    Quote,
    /// `-idirafter`: searched after all other directories.
    After,
}

impl IncludeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Include => "include",
            Self::System => "system",
            Self::Quote => "quote",
            Self::After => "after",
        }
    }
}

/// One resolved include search path from an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncludePath {
    pub path: PathBuf,
    pub kind: IncludeKind,
}

/// One validated entry: a translation unit under one effective
/// compile configuration. `arguments` holds the entry arguments
/// after the compiler, minus the source token, `-c`, the output
/// option, and dependency-generation spellings; flag order and
/// joined/separate spellings are otherwise preserved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompileContext {
    /// Canonical source file inside the expected source root.
    pub source_file: PathBuf,
    /// Resolved entry working directory.
    pub directory: PathBuf,
    /// The probed executable this entry named.
    pub compiler: PathBuf,
    pub compiler_kind: CppCompilerKind,
    /// Effective arguments, without the compiler token.
    pub arguments: Vec<String>,
    /// Parsed `-D` defines as `(name, value)`; a bare `-DNAME`
    /// carries value `1`.
    pub defines: Vec<(String, String)>,
    /// Parsed include search paths, resolved against `directory`.
    pub include_paths: Vec<IncludePath>,
    /// The `-std=` value when the entry spells one.
    pub standard: Option<String>,
    /// Stable signature over the directory and effective flags
    /// with defines and include paths in resolved form. Two
    /// entries for one source under different configurations have
    /// different signatures; identical entries share one.
    pub config_signature: String,
}

impl CompileContext {
    /// Arguments a downstream run feeds to the probed compiler:
    /// the probed executable first, then the effective arguments,
    /// then the source file. Mode flags such as `-E` or `-fsyntax-only`
    /// are the caller's to insert; nothing here rewrites the file.
    pub fn downstream_arguments(&self) -> Vec<OsString> {
        let mut argv: Vec<OsString> = Vec::with_capacity(self.arguments.len() + 2);
        argv.push(self.compiler.as_os_str().to_os_string());
        argv.extend(self.arguments.iter().map(OsString::from));
        argv.push(self.source_file.as_os_str().to_os_string());
        argv
    }
}

/// A validated compilation database: every entry in file order,
/// multi-entry translation units preserved as separate contexts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CppCompileDatabase {
    entries: Vec<CompileContext>,
    database_path: PathBuf,
    build_dir: PathBuf,
    source_root: PathBuf,
}

impl CppCompileDatabase {
    /// Assemble a validated database from already-parsed contexts.
    /// Used by the loader; scope resolution consumes the same
    /// shape without re-reading the database file.
    pub(crate) fn from_contexts(
        entries: Vec<CompileContext>,
        database_path: PathBuf,
        build_dir: PathBuf,
        source_root: PathBuf,
    ) -> Self {
        Self {
            entries,
            database_path,
            build_dir,
            source_root,
        }
    }

    /// All entries, in database order.
    pub fn entries(&self) -> &[CompileContext] {
        &self.entries
    }

    /// The canonical database path that was loaded.
    pub fn database_path(&self) -> &Path {
        &self.database_path
    }

    /// The canonical expected build directory.
    pub fn build_dir(&self) -> &Path {
        &self.build_dir
    }

    /// The canonical expected source root.
    pub fn source_root(&self) -> &Path {
        &self.source_root
    }

    /// Distinct canonical source files, sorted.
    pub fn sources(&self) -> Vec<PathBuf> {
        self.entries
            .iter()
            .map(|entry| entry.source_file.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    /// Every context for one source file, in database order. A
    /// relative `source` resolves against the source root; an
    /// absolute one is canonicalized when it exists. An unknown
    /// source yields no contexts: deciding whether that is a gap
    /// belongs to scope resolution, not to loading.
    pub fn contexts_for_source(&self, source: &Path) -> Vec<&CompileContext> {
        let target = resolve_query(&self.source_root, source);
        self.entries
            .iter()
            .filter(|entry| entry.source_file == target)
            .collect()
    }

    /// Distinct config signatures for one source, in the order the
    /// database first presents them.
    pub fn config_signatures_for_source(&self, source: &Path) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        for entry in self.contexts_for_source(source) {
            if !seen.contains(&entry.config_signature) {
                seen.push(entry.config_signature.clone());
            }
        }
        seen
    }
}

/// Load and validate the compilation database at
/// `expectation.database_path` against the probed toolchain. The
/// database must sit directly in the expected build directory;
/// every entry compiler must be one of the probed executables.
pub fn load_compile_database(
    toolchain: &CppToolchain,
    expectation: &CppCompileDbExpectation,
) -> Result<CppCompileDatabase, CppCompileDbError> {
    load_with_compilers(
        expectation,
        toolchain.clang_executable(),
        toolchain.clangxx_executable(),
    )
}

fn load_with_compilers(
    expectation: &CppCompileDbExpectation,
    clang: &Path,
    clangxx: &Path,
) -> Result<CppCompileDatabase, CppCompileDbError> {
    let build_dir = canonical_root(&expectation.build_dir, "build directory")?;
    let source_root = canonical_root(&expectation.source_root, "source root")?;
    let database_path = match fs::canonicalize(&expectation.database_path) {
        Ok(path) => strip_verbatim(path),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(CppCompileDbError::new(
                CppCompileDbStatus::MissingDatabase,
                None,
                format!(
                    "compilation database not found: {}",
                    expectation.database_path.display()
                ),
            ));
        }
        Err(err) => {
            return Err(CppCompileDbError::new(
                CppCompileDbStatus::IoFailed,
                None,
                format!("cannot resolve compilation database: {err}"),
            ));
        }
    };
    let database_dir = database_path
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            CppCompileDbError::new(
                CppCompileDbStatus::WrongTree,
                None,
                "compilation database has no parent directory".to_string(),
            )
        })?;
    if database_dir != build_dir {
        return Err(CppCompileDbError::new(
            CppCompileDbStatus::WrongTree,
            None,
            format!(
                "compilation database is in {}, not the expected build directory {}",
                database_dir.display(),
                build_dir.display()
            ),
        ));
    }
    let text = match fs::read_to_string(&database_path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return Err(CppCompileDbError::new(
                CppCompileDbStatus::MissingDatabase,
                None,
                format!(
                    "compilation database not found: {}",
                    database_path.display()
                ),
            ));
        }
        Err(err) => {
            return Err(CppCompileDbError::new(
                CppCompileDbStatus::IoFailed,
                None,
                format!("cannot read compilation database: {err}"),
            ));
        }
    };
    let mut database = parse_compile_database(
        &text,
        clang,
        clangxx,
        &build_dir,
        &source_root,
        &database_dir,
    )?;
    database.database_path = database_path;
    Ok(database)
}

fn canonical_root(path: &Path, what: &str) -> Result<PathBuf, CppCompileDbError> {
    fs::canonicalize(path).map(strip_verbatim).map_err(|_| {
        CppCompileDbError::new(
            CppCompileDbStatus::WrongTree,
            None,
            format!(
                "expected {what} {} is not present in this snapshot",
                path.display()
            ),
        )
    })
}

/// Drop the Windows verbatim (`\\?\`) prefix canonicalization adds,
/// so canonical roots compare equal to paths derived from them.
pub(crate) fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    let Some(rest) = text.strip_prefix(r"\\?\") else {
        return path;
    };
    if let Some(unc) = rest.strip_prefix("UNC\\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    PathBuf::from(rest)
}

/// Lexically resolve `.` and `..` without touching the filesystem.
fn lexical_normalize(path: PathBuf) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                let last_is_normal =
                    matches!(out.components().next_back(), Some(Component::Normal(_)));
                if last_is_normal {
                    out.pop();
                } else if !out.is_absolute() {
                    out.push(component.as_os_str());
                }
            }
            Component::Normal(_) => out.push(component.as_os_str()),
        }
    }
    out
}

pub(crate) fn resolve_against(base: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        lexical_normalize(path.to_path_buf())
    } else {
        lexical_normalize(base.join(path))
    }
}

/// Canonical form when `path` exists, else its lexical form
/// resolved under `base` when relative.
fn clean_or_lexical(base: &Path, path: &Path) -> PathBuf {
    let joined = base.join(path);
    match fs::canonicalize(&joined) {
        Ok(canonical) => strip_verbatim(canonical),
        Err(_) => resolve_against(base, path),
    }
}

fn resolve_query(source_root: &Path, source: &Path) -> PathBuf {
    if source.is_absolute() {
        match fs::canonicalize(source) {
            Ok(canonical) => strip_verbatim(canonical),
            Err(_) => lexical_normalize(source.to_path_buf()),
        }
    } else {
        clean_or_lexical(source_root, source)
    }
}

fn compare_key(path: &Path) -> String {
    let key = lexical_normalize(path.to_path_buf())
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    #[cfg(windows)]
    {
        key.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        key
    }
}

fn same_executable(candidate: &str, probed: &Path) -> bool {
    let candidate = Path::new(candidate);
    candidate.is_absolute() && compare_key(candidate) == compare_key(probed)
}

fn parse_compile_database(
    text: &str,
    clang: &Path,
    clangxx: &Path,
    build_dir: &Path,
    source_root: &Path,
    database_dir: &Path,
) -> Result<CppCompileDatabase, CppCompileDbError> {
    let value: Value = serde_json::from_str(text).map_err(|err| {
        CppCompileDbError::malformed(
            None,
            format!("compilation database is not valid JSON: {err}"),
        )
    })?;
    let Some(entries) = value.as_array() else {
        return Err(CppCompileDbError::malformed(
            None,
            "compilation database is not a JSON array".to_string(),
        ));
    };
    if entries.is_empty() {
        return Err(CppCompileDbError::new(
            CppCompileDbStatus::EmptyDatabase,
            None,
            "compilation database has no entries".to_string(),
        ));
    }
    let mut contexts: Vec<CompileContext> = Vec::with_capacity(entries.len());
    // The first bad entry fails the whole load: returning the
    // entries before it would let a partial database pass as full.
    for (index, entry) in entries.iter().enumerate() {
        contexts.push(parse_entry(
            entry,
            index,
            clang,
            clangxx,
            build_dir,
            source_root,
            database_dir,
        )?);
    }
    Ok(CppCompileDatabase::from_contexts(
        contexts,
        database_dir.join("compile_commands.json"),
        build_dir.to_path_buf(),
        source_root.to_path_buf(),
    ))
}

fn required_string<'a>(
    object: &'a serde_json::Map<String, Value>,
    key: &str,
    entry_index: usize,
) -> Result<&'a str, CppCompileDbError> {
    match object.get(key) {
        Some(Value::String(text)) if !text.is_empty() => Ok(text),
        Some(Value::String(_)) => Err(CppCompileDbError::malformed(
            Some(entry_index),
            format!("entry field {key:?} is empty"),
        )),
        Some(_) => Err(CppCompileDbError::malformed(
            Some(entry_index),
            format!("entry field {key:?} is not a string"),
        )),
        None => Err(CppCompileDbError::malformed(
            Some(entry_index),
            format!("entry is missing field {key:?}"),
        )),
    }
}

fn parse_entry(
    entry: &Value,
    entry_index: usize,
    clang: &Path,
    clangxx: &Path,
    build_dir: &Path,
    source_root: &Path,
    database_dir: &Path,
) -> Result<CompileContext, CppCompileDbError> {
    let unsupported = |reason: String| {
        CppCompileDbError::new(
            CppCompileDbStatus::UnsupportedEntry,
            Some(entry_index),
            reason,
        )
    };
    let wrong_tree = |reason: String| {
        CppCompileDbError::new(CppCompileDbStatus::WrongTree, Some(entry_index), reason)
    };
    let Some(object) = entry.as_object() else {
        return Err(CppCompileDbError::malformed(
            Some(entry_index),
            "entry is not a JSON object".to_string(),
        ));
    };
    let directory_text = required_string(object, "directory", entry_index)?;
    let file_text = required_string(object, "file", entry_index)?;
    let output_text = match object.get("output") {
        None => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(_) => {
            return Err(CppCompileDbError::malformed(
                Some(entry_index),
                "entry field \"output\" is not a string".to_string(),
            ));
        }
    };

    let argv: Vec<String> = match (object.get("command"), object.get("arguments")) {
        (Some(_), Some(_)) => {
            return Err(CppCompileDbError::malformed(
                Some(entry_index),
                "entry carries both \"command\" and \"arguments\"".to_string(),
            ));
        }
        (None, None) => {
            return Err(CppCompileDbError::malformed(
                Some(entry_index),
                "entry carries neither \"command\" nor \"arguments\"".to_string(),
            ));
        }
        (Some(Value::String(command)), None) => split_command(command, entry_index)?,
        (Some(_), None) => {
            return Err(CppCompileDbError::malformed(
                Some(entry_index),
                "entry field \"command\" is not a string".to_string(),
            ));
        }
        (None, Some(Value::Array(items))) => {
            let mut argv: Vec<String> = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::String(text) => argv.push(text.clone()),
                    _ => {
                        return Err(CppCompileDbError::malformed(
                            Some(entry_index),
                            "entry field \"arguments\" holds a non-string element".to_string(),
                        ));
                    }
                }
            }
            if argv.is_empty() || argv[0].is_empty() {
                return Err(CppCompileDbError::malformed(
                    Some(entry_index),
                    "entry \"arguments\" has no compiler".to_string(),
                ));
            }
            argv
        }
        (None, Some(_)) => {
            return Err(CppCompileDbError::malformed(
                Some(entry_index),
                "entry field \"arguments\" is not an array".to_string(),
            ));
        }
    };

    // The compiler is the trust boundary: only the exact probed
    // executables may name a compile. A relative name, a wrapper,
    // or another installation's compiler is a different executable
    // than the one that was probed, whatever its version claims.
    let (compiler, compiler_kind) = if same_executable(&argv[0], clang) {
        (clang.to_path_buf(), CppCompilerKind::Clang)
    } else if same_executable(&argv[0], clangxx) {
        (clangxx.to_path_buf(), CppCompilerKind::Clangxx)
    } else {
        return Err(unsupported(format!(
            "entry compiler {:?} is not a probed executable",
            argv[0]
        )));
    };
    if argv.get(1).map(String::as_str) == Some("-cc1") {
        return Err(unsupported(
            "entry invokes the internal -cc1 driver instead of the probed compiler".to_string(),
        ));
    }
    if argv.iter().any(|arg| arg.len() > 1 && arg.starts_with('@')) {
        return Err(unsupported(
            "entry uses a response file, which would hide flags from validation".to_string(),
        ));
    }

    let entry_dir_lexical = resolve_against(database_dir, Path::new(directory_text));
    let directory = clean_or_lexical(database_dir, &entry_dir_lexical);
    if !directory.starts_with(build_dir) && !directory.starts_with(source_root) {
        return Err(wrong_tree(format!(
            "entry directory {} is outside the expected build tree and source root",
            directory.display()
        )));
    }

    let file_lexical = resolve_against(&entry_dir_lexical, Path::new(file_text));
    let source_file = match fs::canonicalize(&file_lexical) {
        Ok(path) if path.is_file() => strip_verbatim(path),
        _ => {
            return Err(CppCompileDbError::new(
                CppCompileDbStatus::StaleSource,
                Some(entry_index),
                format!(
                    "entry source {} is not present in this snapshot",
                    file_lexical.display()
                ),
            ));
        }
    };
    if !source_file.starts_with(source_root) {
        return Err(wrong_tree(format!(
            "entry source {} is outside the expected source root {}",
            source_file.display(),
            source_root.display()
        )));
    }

    // The TO must be the token the flags actually compiled, not
    // merely a neighboring field; without that binding the flags
    // say nothing about this source.
    let mut source_tokens: Vec<usize> = Vec::new();
    for (index, arg) in argv.iter().enumerate().skip(1) {
        if arg.starts_with('-') {
            continue;
        }
        let resolved = resolve_against(&entry_dir_lexical, Path::new(arg));
        let names_source = resolved == file_lexical
            || resolved == source_file
            || fs::canonicalize(&resolved)
                .map(|p| strip_verbatim(p) == source_file)
                .unwrap_or(false);
        if names_source {
            source_tokens.push(index);
        }
    }
    let source_token = match source_tokens[..] {
        [only] => only,
        [] => {
            return Err(CppCompileDbError::malformed(
                Some(entry_index),
                format!("entry file field {file_text:?} does not appear in its command"),
            ));
        }
        _ => {
            return Err(unsupported(
                "entry command names the same source file more than once".to_string(),
            ));
        }
    };

    let scan = scan_arguments(&argv, source_token, &directory, output_text.as_deref()).map_err(
        |mut err| {
            if err.entry_index.is_none() {
                err.entry_index = Some(entry_index);
            }
            err
        },
    )?;

    Ok(CompileContext {
        source_file,
        directory,
        compiler,
        compiler_kind,
        arguments: scan.arguments,
        defines: scan.defines,
        include_paths: scan.include_paths,
        standard: scan.standard,
        config_signature: scan.config_signature,
    })
}

#[cfg(test)]
#[path = "cpp_compile_db_tests.rs"]
mod tests;
