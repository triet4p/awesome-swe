use super::ScopeError;

/// Validate a portable pattern: POSIX separators, case-sensitive, `*`
/// does not cross `/`, a whole-segment `**` does. Absolute paths, drive
/// prefixes, backslashes, and `.`/`..` segments are rejected.
pub fn validate_glob(pattern: &str) -> Result<(), ScopeError> {
    validate_posix_path(pattern)?;
    if pattern
        .split('/')
        .any(|seg| seg.contains("**") && seg != "**")
    {
        return Err(ScopeError::InvalidGlob(pattern.to_string()));
    }
    Ok(())
}

/// Validate a repo-relative POSIX path (patterns and concrete paths).
pub fn validate_posix_path(path: &str) -> Result<(), ScopeError> {
    let bad = || ScopeError::InvalidPath(path.to_string());
    if path.is_empty()
        || path.contains('\\')
        || path.chars().any(char::is_control)
        || path.starts_with('/')
    {
        return Err(bad());
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return Err(bad());
    }
    if path
        .split('/')
        .any(|s| s.is_empty() || s == "." || s == "..")
    {
        return Err(bad());
    }
    Ok(())
}

/// Case-sensitive portable glob match. Invalid patterns or paths never match.
pub fn glob_matches(pattern: &str, path: &str) -> bool {
    if validate_glob(pattern).is_err() || validate_posix_path(path).is_err() {
        return false;
    }
    let pat: Vec<&str> = pattern.split('/').collect();
    let segs: Vec<&str> = path.split('/').collect();
    match_segments(&pat, &segs)
}

fn match_segments(pat: &[&str], path: &[&str]) -> bool {
    let Some((head, rest)) = pat.split_first() else {
        return path.is_empty();
    };
    if *head == "**" {
        // A trailing `/**` requires at least one segment below the prefix;
        // a middle `**` may match zero segments (`a/**/b` matches `a/b`).
        if rest.is_empty() {
            return !path.is_empty();
        }
        return (0..=path.len()).any(|skip| match_segments(rest, &path[skip..]));
    }
    let Some((first, path_rest)) = path.split_first() else {
        return false;
    };
    segment_matches(head.as_bytes(), first.as_bytes()) && match_segments(rest, path_rest)
}

fn segment_matches(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    let (mut star, mut retry) = (usize::MAX, 0);
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == b'*' || pattern[p] == text[t]) {
            if pattern[p] == b'*' {
                star = p;
                retry = t;
                p += 1;
            } else {
                p += 1;
                t += 1;
            }
        } else if star != usize::MAX {
            p = star + 1;
            retry += 1;
            t = retry;
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|b| *b == b'*')
}
