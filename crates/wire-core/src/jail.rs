use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum JailError {
    #[error("path escapes allowed workspace root: {0}")]
    EscapesRoot(String),
    #[error("invalid path: {0}")]
    Invalid(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone)]
pub enum AccessScope {
    /// Global `/mcp` scope rooted at `root` (optionally allowing other drives/partitions).
    Global {
        root: PathBuf,
        allow_all_partitions: bool,
    },
    /// Hard-jailed `/mcp/d/{slug}` scope locked strictly within `root`.
    Jailed { slug: String, root: PathBuf },
}

impl AccessScope {
    pub fn base_dir(&self) -> &Path {
        match self {
            AccessScope::Global { root, .. } | AccessScope::Jailed { root, .. } => root.as_path(),
        }
    }

    pub fn slug(&self) -> Option<&str> {
        match self {
            AccessScope::Global { .. } => None,
            AccessScope::Jailed { slug, .. } => Some(slug.as_str()),
        }
    }

    /// Resolve a user- or AI-supplied path safely under this scope.
    ///
    /// Canonicalizes existing paths and ancestors so neither `../` traversal nor
    /// symlinks (including dangling symlinks) can escape the jail boundary.
    pub fn resolve(&self, requested: &str) -> Result<PathBuf, JailError> {
        if requested.contains('\0') {
            return Err(JailError::Invalid("path contains NUL byte".to_string()));
        }

        let trimmed = requested.trim();
        if trimmed.is_empty() || trimmed == "." {
            return canonicalize_or_lexical(self.base_dir());
        }

        let req_path = Path::new(trimmed);
        match self {
            AccessScope::Global {
                root,
                allow_all_partitions,
            } => {
                let candidate = if req_path.is_absolute() {
                    req_path.to_path_buf()
                } else {
                    root.join(req_path)
                };
                if *allow_all_partitions {
                    canonicalize_or_lexical_allow_missing(&candidate)
                } else {
                    ensure_within(root, &candidate)
                }
            }
            AccessScope::Jailed { root, .. } => {
                let candidate = if req_path.is_absolute() {
                    req_path.to_path_buf()
                } else {
                    root.join(req_path)
                };
                ensure_within(root, &candidate)
            }
        }
    }
}

fn ensure_within(root: &Path, candidate: &Path) -> Result<PathBuf, JailError> {
    let canon_root = canonicalize_or_lexical(root)?;
    let resolved = resolve_with_symlink_check(candidate)?;

    if !resolved.starts_with(&canon_root) {
        return Err(JailError::EscapesRoot(candidate.display().to_string()));
    }
    Ok(resolved)
}

fn canonicalize_or_lexical(path: &Path) -> Result<PathBuf, JailError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(fs::canonicalize(path)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(normalize_lexical(path)),
        Err(e) => Err(JailError::Io(e)),
    }
}

fn canonicalize_or_lexical_allow_missing(path: &Path) -> Result<PathBuf, JailError> {
    let normalized = normalize_lexical(path);
    match resolve_with_symlink_check(&normalized) {
        Ok(p) => Ok(p),
        Err(JailError::Invalid(_)) => Err(JailError::Invalid(format!(
            "dangling symlink rejected: {}",
            path.display()
        ))),
        Err(e) => Err(e),
    }
}

/// Resolve `candidate` by canonicalizing its deepest existing ancestor.
/// Rejects dangling symlinks so writes cannot follow a symlink outside the jail.
fn resolve_with_symlink_check(candidate: &Path) -> Result<PathBuf, JailError> {
    let normalized = normalize_lexical(candidate);
    let mut ancestor: &Path = &normalized;
    let mut tail: Vec<OsString> = Vec::new();

    loop {
        match fs::symlink_metadata(ancestor) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    // Reject dangling symlinks rather than falling through to their parent.
                    let canon = fs::canonicalize(ancestor).map_err(|_| {
                        JailError::Invalid(format!(
                            "dangling symlink rejected: {}",
                            ancestor.display()
                        ))
                    })?;
                    let mut out = canon;
                    for part in tail.into_iter().rev() {
                        out.push(part);
                    }
                    return Ok(normalize_lexical(&out));
                }
                let mut out = fs::canonicalize(ancestor)?;
                for part in tail.into_iter().rev() {
                    out.push(part);
                }
                return Ok(normalize_lexical(&out));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                match ancestor.file_name() {
                    Some(name) => {
                        tail.push(name.to_os_string());
                        match ancestor.parent() {
                            Some(parent) => ancestor = parent,
                            None => return Ok(normalized),
                        }
                    }
                    None => return Ok(normalized),
                }
            }
            Err(e) => return Err(JailError::Io(e)),
        }
    }
}

/// Lexically collapse `.` and `..` without touching the filesystem.
pub fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                let can_pop = matches!(out.components().next_back(), Some(Component::Normal(_)));
                if can_pop {
                    out.pop();
                } else if !out.is_absolute() {
                    out.push("..");
                }
            }
            Component::Normal(part) => out.push(part),
        }
    }
    out
}

/// Convert platform path separators to `/` for display and policy matching.
pub fn normalize_display(path: &str) -> String {
    path.replace('\\', "/")
}

/// Return a forward-slash relative display path if `target` lies inside `root`.
pub fn relative_display(root: &Path, target: &Path) -> String {
    let canon_root = fs::canonicalize(root).unwrap_or_else(|_| normalize_lexical(root));
    let rel = target.strip_prefix(&canon_root).unwrap_or(target);
    let s = normalize_display(&rel.to_string_lossy());
    if s.is_empty() {
        ".".to_string()
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn allows_valid_relative_and_nested_new_paths() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("hello.txt");
        fs::write(&file, "hi").unwrap();

        let scope = AccessScope::Jailed {
            slug: "repo".to_string(),
            root: dir.path().to_path_buf(),
        };

        let root_resolved = scope.resolve(".").unwrap();
        assert_eq!(root_resolved, fs::canonicalize(dir.path()).unwrap());

        let existing = scope.resolve("hello.txt").unwrap();
        assert_eq!(existing, fs::canonicalize(&file).unwrap());

        let nested = scope.resolve("src/nested/new_file.rs").unwrap();
        assert!(nested.starts_with(&root_resolved));
    }

    #[test]
    fn blocks_parent_traversal_escape() {
        let parent = tempdir().unwrap();
        let jail = parent.path().join("jail");
        let secret = parent.path().join("secret.txt");
        fs::create_dir_all(&jail).unwrap();
        fs::write(&secret, "top-secret").unwrap();

        let scope = AccessScope::Jailed {
            slug: "repo".to_string(),
            root: jail,
        };

        assert!(matches!(
            scope.resolve("../secret.txt"),
            Err(JailError::EscapesRoot(_))
        ));
        assert!(matches!(
            scope.resolve("sub/../../secret.txt"),
            Err(JailError::EscapesRoot(_))
        ));
        assert!(matches!(
            scope.resolve(&secret.to_string_lossy()),
            Err(JailError::EscapesRoot(_))
        ));
    }

    #[test]
    fn blocks_prefix_collision_sibling_directory() {
        let parent = tempdir().unwrap();
        let jail = parent.path().join("repo");
        let sibling = parent.path().join("repo-private");
        fs::create_dir_all(&jail).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        let target = sibling.join("data.txt");
        fs::write(&target, "nope").unwrap();

        let scope = AccessScope::Jailed {
            slug: "repo".to_string(),
            root: jail,
        };

        assert!(matches!(
            scope.resolve("../repo-private/data.txt"),
            Err(JailError::EscapesRoot(_))
        ));
        assert!(matches!(
            scope.resolve(&target.to_string_lossy()),
            Err(JailError::EscapesRoot(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn blocks_symlink_and_dangling_symlink_escapes() {
        use std::os::unix::fs::symlink;

        let parent = tempdir().unwrap();
        let jail = parent.path().join("jail");
        let outside = parent.path().join("outside");
        fs::create_dir_all(&jail).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.txt"), "leaked").unwrap();

        let link_dir = jail.join("escape_dir");
        symlink(&outside, &link_dir).unwrap();

        let dangling = jail.join("dangling_out");
        symlink(outside.join("new_evil.txt"), &dangling).unwrap();

        let scope = AccessScope::Jailed {
            slug: "repo".to_string(),
            root: jail,
        };

        assert!(matches!(
            scope.resolve("escape_dir/secret.txt"),
            Err(JailError::EscapesRoot(_))
        ));
        assert!(matches!(
            scope.resolve("escape_dir/sub/created.txt"),
            Err(JailError::EscapesRoot(_))
        ));
        assert!(matches!(
            scope.resolve("dangling_out"),
            Err(JailError::Invalid(_))
        ));
    }

    #[test]
    fn blocks_nul_byte_in_path() {
        let dir = tempdir().unwrap();
        let scope = AccessScope::Jailed {
            slug: "repo".to_string(),
            root: dir.path().to_path_buf(),
        };
        assert!(matches!(
            scope.resolve("foo\0bar"),
            Err(JailError::Invalid(_))
        ));
    }
}
