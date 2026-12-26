use lru::LruCache;
use serde::{Deserialize, Serialize};
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

pub const DEFAULT_DELTA_CAPACITY: usize = 512;
const MAX_CACHED_FILE_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone)]
struct DeltaEntry {
    blake3_hash: String,
    content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DeltaResult {
    Unchanged {
        hash: String,
        bytes_saved: usize,
    },
    Diff {
        hash: String,
        prev_hash: String,
        diff: String,
        bytes_saved: usize,
    },
    Full {
        hash: String,
        content: String,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
pub struct DeltaStats {
    pub hits_unchanged: u64,
    pub hits_diff: u64,
    pub misses: u64,
    pub bytes_saved: u64,
    pub tokens_saved_est: u64,
    pub cached_entries: usize,
}

/// Bounded LRU cache tracking `(session_id, canonical_path) -> (blake3_hash, last_content)`.
pub struct DeltaCache {
    cache: Mutex<LruCache<(String, PathBuf), DeltaEntry>>,
    hits_unchanged: AtomicU64,
    hits_diff: AtomicU64,
    misses: AtomicU64,
    bytes_saved: AtomicU64,
}

impl Default for DeltaCache {
    fn default() -> Self {
        Self::new(DEFAULT_DELTA_CAPACITY)
    }
}

impl DeltaCache {
    pub fn new(capacity: usize) -> Self {
        let cap = NonZeroUsize::new(capacity.max(1)).expect("non-zero capacity");
        Self {
            cache: Mutex::new(LruCache::new(cap)),
            hits_unchanged: AtomicU64::new(0),
            hits_diff: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            bytes_saved: AtomicU64::new(0),
        }
    }

    pub fn hash_content(content: &str) -> String {
        blake3::hash(content.as_bytes()).to_hex().to_string()
    }

    /// Check the cache for `(session_id, canonical_path)` and update with the latest content.
    ///
    /// When `delta_only` is `false`, returns `DeltaResult::Full` while priming the cache for
    /// subsequent delta reads.
    pub fn check_and_update(
        &self,
        session_id: &str,
        canonical_path: PathBuf,
        display_path: &str,
        content: &str,
        delta_only: bool,
    ) -> DeltaResult {
        let hash = Self::hash_content(content);
        let key = (session_id.to_string(), canonical_path);

        let previous = {
            let mut guard = match self.cache.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.get(&key).cloned()
        };

        let result = match previous {
            Some(prev) if delta_only && prev.blake3_hash == hash => {
                let saved = content.len();
                self.hits_unchanged.fetch_add(1, Ordering::Relaxed);
                self.bytes_saved.fetch_add(saved as u64, Ordering::Relaxed);
                DeltaResult::Unchanged {
                    hash: hash.clone(),
                    bytes_saved: saved,
                }
            }
            Some(prev) if delta_only => {
                let diff = simple_unified_diff(display_path, &prev.content, content);
                let saved = content.len().saturating_sub(diff.len());
                self.hits_diff.fetch_add(1, Ordering::Relaxed);
                self.bytes_saved.fetch_add(saved as u64, Ordering::Relaxed);
                DeltaResult::Diff {
                    hash: hash.clone(),
                    prev_hash: prev.blake3_hash,
                    diff,
                    bytes_saved: saved,
                }
            }
            _ => {
                self.misses.fetch_add(1, Ordering::Relaxed);
                DeltaResult::Full {
                    hash: hash.clone(),
                    content: content.to_string(),
                }
            }
        };

        if content.len() <= MAX_CACHED_FILE_BYTES {
            let mut guard = match self.cache.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.put(
                key,
                DeltaEntry {
                    blake3_hash: hash,
                    content: content.to_string(),
                },
            );
        }

        result
    }

    pub fn invalidate_path(&self, canonical_path: &PathBuf) {
        let mut guard = match self.cache.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let keys_to_drop: Vec<(String, PathBuf)> = guard
            .iter()
            .filter(|((_, p), _)| p == canonical_path)
            .map(|(k, _)| k.clone())
            .collect();
        for k in keys_to_drop {
            guard.pop(&k);
        }
    }

    pub fn stats(&self) -> DeltaStats {
        let cached_entries = match self.cache.lock() {
            Ok(g) => g.len(),
            Err(p) => p.into_inner().len(),
        };
        let bytes_saved = self.bytes_saved.load(Ordering::Relaxed);
        DeltaStats {
            hits_unchanged: self.hits_unchanged.load(Ordering::Relaxed),
            hits_diff: self.hits_diff.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            bytes_saved,
            // ~4 bytes per LLM token average heuristic
            tokens_saved_est: bytes_saved / 4,
            cached_entries,
        }
    }
}

/// Compact unified diff generator (3 lines of context) with zero external dependencies.
fn simple_unified_diff(path: &str, old: &str, new: &str) -> String {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();

    let mut prefix = 0usize;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }

    let mut old_end = old_lines.len();
    let mut new_end = new_lines.len();
    while old_end > prefix && new_end > prefix && old_lines[old_end - 1] == new_lines[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }

    if prefix == old_lines.len() && prefix == new_lines.len() {
        return String::new();
    }

    let ctx = 3usize;
    let hunk_old_start = prefix.saturating_sub(ctx);
    let hunk_new_start = prefix.saturating_sub(ctx);
    let hunk_old_end = (old_end + ctx).min(old_lines.len());
    let hunk_new_end = (new_end + ctx).min(new_lines.len());

    let old_count = hunk_old_end - hunk_old_start;
    let new_count = hunk_new_end - hunk_new_start;

    let mut out = format!(
        "--- a/{path}\n+++ b/{path}\n@@ -{},{} +{},{} @@\n",
        hunk_old_start + 1,
        old_count,
        hunk_new_start + 1,
        new_count
    );

    for line in &old_lines[hunk_old_start..prefix] {
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
    for line in &old_lines[prefix..old_end] {
        out.push('-');
        out.push_str(line);
        out.push('\n');
    }
    for line in &new_lines[prefix..new_end] {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    for line in &old_lines[old_end..hunk_old_end] {
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delta_cache_returns_full_then_unchanged_then_diff() {
        let cache = DeltaCache::new(16);
        let path = PathBuf::from("/repo/src/lib.rs");
        let v1 = "line 1\nline 2\nline 3\nline 4\nline 5\nline 6\nline 7\nline 8\n";

        let r1 = cache.check_and_update("sess-1", path.clone(), "src/lib.rs", v1, true);
        assert!(matches!(r1, DeltaResult::Full { .. }));

        let r2 = cache.check_and_update("sess-1", path.clone(), "src/lib.rs", v1, true);
        match r2 {
            DeltaResult::Unchanged { hash, bytes_saved } => {
                assert_eq!(hash, DeltaCache::hash_content(v1));
                assert_eq!(bytes_saved, v1.len());
            }
            other => panic!("expected Unchanged, got {other:?}"),
        }

        let v2 = "line 1\nline 2\nline 3\nline 4 UPDATED\nline 5\nline 6\nline 7\nline 8\n";
        let r3 = cache.check_and_update("sess-1", path.clone(), "src/lib.rs", v2, true);
        match r3 {
            DeltaResult::Diff { diff, .. } => {
                assert!(diff.contains("-line 4"));
                assert!(diff.contains("+line 4 UPDATED"));
            }
            other => panic!("expected Diff, got {other:?}"),
        }

        let stats = cache.stats();
        assert_eq!(stats.hits_unchanged, 1);
        assert_eq!(stats.hits_diff, 1);
        assert_eq!(stats.misses, 1);
        assert!(stats.bytes_saved > 0);
    }

    #[test]
    fn delta_cache_isolates_sessions() {
        let cache = DeltaCache::new(16);
        let path = PathBuf::from("/repo/a.txt");
        let content = "hello world\n";
        assert!(matches!(
            cache.check_and_update("s1", path.clone(), "a.txt", content, true),
            DeltaResult::Full { .. }
        ));
        assert!(matches!(
            cache.check_and_update("s2", path, "a.txt", content, true),
            DeltaResult::Full { .. }
        ));
    }
}
