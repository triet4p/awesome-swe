//! Canonical scoped paths, OS file locks, and atomic document writes.

use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::{LeaseError, LeaseState};

pub(super) const LEASES_DIR: &str = "leases/v1";
const LOCKS_DIR: &str = "locks";
const TMP_DIR: &str = "tmp";
const TEMP_PREFIX: &str = ".lease-";
const TEMP_SUFFIX: &str = ".tmp";
const STATE_LOCK_SUFFIX: &str = ".state.lock";
const MAX_STATE_BYTES: u64 = 64 * 1024;

pub(super) static OWNER_SEQUENCE: AtomicU64 = AtomicU64::new(0);
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(super) struct Scope {
    pub(super) canonical_state: PathBuf,
    pub(super) roots: super::StoreRoots,
}

impl Scope {
    pub(super) fn for_roots(roots: &super::StoreRoots) -> Result<Self, LeaseError> {
        let lexical = |path: &Path| -> Option<PathBuf> {
            if !path.is_absolute() {
                return None;
            }
            let mut out = PathBuf::new();
            for part in path.components() {
                match part {
                    Component::Prefix(_) | Component::RootDir => out.push(part.as_os_str()),
                    Component::CurDir => {}
                    Component::ParentDir => {
                        out.pop();
                    }
                    Component::Normal(name) => out.push(name),
                }
            }
            Some(out)
        };
        let canonical = |path: &Path| -> Option<PathBuf> {
            let normalized = lexical(path)?;
            match fs::canonicalize(&normalized) {
                Ok(found) => Some(found),
                Err(_) => Some(
                    fs::canonicalize(normalized.parent()?)
                        .ok()?
                        .join(normalized.file_name()?),
                ),
            }
        };
        let state_lexical = lexical(&roots.state_root).ok_or(LeaseError::UntrustedRoot)?;
        let canonical_state = canonical(&roots.state_root).ok_or(LeaseError::UntrustedRoot)?;
        for other in [
            &roots.candidate_root,
            &roots.receipt_root,
            &roots.artifacts_root,
        ] {
            let other_lexical = lexical(other).ok_or(LeaseError::UntrustedRoot)?;
            let other_canonical = canonical(other).ok_or(LeaseError::UntrustedRoot)?;
            if state_lexical.starts_with(&other_lexical)
                || other_lexical.starts_with(&state_lexical)
                || canonical_state.starts_with(&other_canonical)
                || other_canonical.starts_with(&canonical_state)
            {
                return Err(LeaseError::UntrustedRoot);
            }
        }
        if !canonical_state.is_dir() {
            return Err(LeaseError::UntrustedRoot);
        }
        Ok(Self {
            canonical_state,
            roots: roots.clone(),
        })
    }

    pub(super) fn new(
        canonical_state: &Path,
        roots: &super::StoreRoots,
    ) -> Result<Self, LeaseError> {
        if !canonical_state.is_absolute() {
            return Err(LeaseError::UntrustedRoot);
        }
        Ok(Self {
            canonical_state: canonical_state.to_path_buf(),
            roots: roots.clone(),
        })
    }

    pub(super) fn leases_dir(&self) -> PathBuf {
        self.canonical_state.join(LEASES_DIR)
    }

    pub(super) fn locks_dir(&self) -> PathBuf {
        self.leases_dir().join(LOCKS_DIR)
    }

    pub(super) fn tmp_dir(&self) -> PathBuf {
        self.leases_dir().join(TMP_DIR)
    }

    pub(super) fn state_path(&self, stem: &str) -> PathBuf {
        self.leases_dir().join(format!("{stem}.json"))
    }

    pub(super) fn state_lock_path(&self, stem: &str) -> PathBuf {
        self.leases_dir()
            .join(format!("{TEMP_PREFIX}{stem}{STATE_LOCK_SUFFIX}"))
    }

    pub(super) fn lock_path(&self, stem: &str, consumer_id: &str) -> PathBuf {
        self.locks_dir().join(format!("{stem}.{consumer_id}.lock"))
    }

    pub(super) fn ensure_dirs(&self) -> Result<(), LeaseError> {
        fs::create_dir_all(self.locks_dir())
            .and_then(|_| fs::create_dir_all(self.tmp_dir()))
            .map_err(|_| LeaseError::WriteFailed)
    }
}

pub(super) struct StateLock(File);

/// Windows exclusive handle (`dwShareMode = 0`): only one handle may exist
/// at a time, and the OS closes that handle when the owning process dies.
#[cfg(windows)]
fn exclusive_open(path: &Path, create: bool) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    OpenOptions::new()
        .create(create)
        .read(true)
        .write(true)
        .share_mode(0)
        .open(path)
}

#[cfg(not(windows))]
fn exclusive_open(_path: &Path, _create: bool) -> std::io::Result<File> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "lease liveness requires Windows exclusive handle semantics",
    ))
}

fn is_contention(err: &std::io::Error) -> bool {
    #[cfg(windows)]
    if matches!(err.raw_os_error(), Some(32 | 33)) {
        // ERROR_SHARING_VIOLATION / ERROR_LOCK_VIOLATION
        return true;
    }
    matches!(
        err.kind(),
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::WouldBlock
    )
}

impl StateLock {
    pub(super) fn acquire(path: &Path) -> Option<Self> {
        // No timer or sleep: yield until the OS releases the competing
        // short-lived state transition handle.
        loop {
            match exclusive_open(path, true) {
                Ok(file) => return Some(Self(file)),
                Err(err) if is_contention(&err) => std::thread::yield_now(),
                Err(_) => return None,
            }
        }
    }
}

impl Drop for StateLock {
    fn drop(&mut self) {
        let _ = self.0.sync_all();
    }
}

#[derive(Debug)]
pub(super) struct LivenessLock {
    file: Option<File>,
    unlocked: bool,
}

impl LivenessLock {
    pub(super) fn unlock(&mut self) {
        if !self.unlocked {
            self.file.take();
            self.unlocked = true;
        }
    }
}

impl Drop for LivenessLock {
    fn drop(&mut self) {
        self.unlock();
    }
}

pub(super) fn open_liveness(
    scope: &Scope,
    stem: &str,
    consumer_id: &str,
) -> Result<LivenessLock, LeaseError> {
    let path = scope.lock_path(stem, consumer_id);
    let canonical_dir =
        fs::canonicalize(scope.locks_dir()).map_err(|_| LeaseError::UntrustedRoot)?;
    // Create the lock file without holding an exclusive handle first, then
    // take the exclusive handle so the file survives process death.
    let created = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|_| LeaseError::LockUnavailable)?;
    drop(created);
    if fs::canonicalize(&path)
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        != Some(canonical_dir)
    {
        return Err(LeaseError::UntrustedRoot);
    }
    let file = exclusive_open(&path, false).map_err(|_| LeaseError::LockUnavailable)?;
    Ok(LivenessLock {
        file: Some(file),
        unlocked: false,
    })
}

/// Fail closed: any error or missing lock file means the owner may be alive.
pub(super) fn all_locks_free(scope: &Scope, state: &LeaseState) -> bool {
    let stem = state.key.file_stem();
    state.consumers.iter().all(|consumer| {
        let path = scope.lock_path(&stem, consumer);
        exclusive_open(&path, false).is_ok()
    })
}

pub(super) fn read_state(path: &Path) -> Option<LeaseState> {
    if fs::metadata(path).ok()?.len() > MAX_STATE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    if bytes.len() as u64 > MAX_STATE_BYTES {
        return None;
    }
    let state: LeaseState = serde_json::from_slice(&bytes).ok()?;
    state.validate().then_some(state)
}

pub(super) fn write_state(scope: &Scope, stem: &str, state: &LeaseState) -> Result<(), LeaseError> {
    if !state.validate() {
        return Err(LeaseError::StateCorrupt);
    }
    let bytes = serde_json::to_vec(state).map_err(|_| LeaseError::StateCorrupt)?;
    if bytes.len() as u64 > MAX_STATE_BYTES {
        return Err(LeaseError::QuotaExceeded);
    }
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temp = scope
        .tmp_dir()
        .join(format!("{TEMP_PREFIX}{stem}.{sequence}{TEMP_SUFFIX}"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|_| LeaseError::WriteFailed)?;
    if file
        .write_all(&bytes)
        .and_then(|_| file.sync_all())
        .is_err()
        || fs::rename(&temp, scope.state_path(stem)).is_err()
    {
        let _ = fs::remove_file(&temp);
        return Err(LeaseError::WriteFailed);
    }
    Ok(())
}

pub(super) fn is_hex_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn is_safe_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub(super) fn hex(bytes: impl AsRef<[u8]>) -> String {
    let mut out = String::with_capacity(64);
    for byte in bytes.as_ref() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}
