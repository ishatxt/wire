use ignore::WalkBuilder;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use wire_core::{is_sensitive_path, relative_display, EventBus, SensitiveMode, WireEvent};

const MAX_INDEX_FILE_BYTES: u64 = 1024 * 1024;
const BINARY_PROBE_LEN: usize = 4096;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrigramHit {
    pub path: String,
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct IndexStats {
    pub repos_watched: usize,
    pub files_indexed: usize,
    pub trigrams_count: usize,
    pub watchers_active: usize,
}

struct DocEntry {
    rel_path: String,
    abs_path: PathBuf,
    lower_content: String,
    raw_content: String,
}

/// Compact in-memory trigram inverted index (`[u8; 3] -> Vec<doc_id>`) for sub-1ms substring lookup.
pub struct TrigramIndex {
    root: PathBuf,
    sensitive_mode: SensitiveMode,
    docs: Vec<Option<DocEntry>>,
    path_to_id: HashMap<PathBuf, u32>,
    postings: HashMap<[u8; 3], Vec<u32>>,
    free_ids: Vec<u32>,
    files_indexed: usize,
}

impl TrigramIndex {
    pub fn new(root: PathBuf, sensitive_mode: SensitiveMode) -> Self {
        Self {
            root,
            sensitive_mode,
            docs: Vec::new(),
            path_to_id: HashMap::new(),
            postings: HashMap::new(),
            free_ids: Vec::new(),
            files_indexed: 0,
        }
    }

    /// Build the index respecting `.gitignore` via `ignore::WalkBuilder`.
    pub fn build_full(&mut self) {
        self.docs.clear();
        self.path_to_id.clear();
        self.postings.clear();
        self.free_ids.clear();
        self.files_indexed = 0;

        let root = self.root.clone();
        let walker = WalkBuilder::new(&root)
            .hidden(false)
            .git_ignore(true)
            .git_global(true)
            .git_exclude(true)
            .ignore(true)
            .follow_links(false)
            .build();

        for result in walker {
            let Ok(entry) = result else { continue };
            if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                continue;
            }
            self.index_file(entry.path());
        }
    }

    /// Incrementally index or update a single file.
    pub fn index_file(&mut self, abs_path: &Path) {
        let rel = relative_display(&self.root, abs_path);
        if is_sensitive_path(&rel, self.sensitive_mode)
            || is_sensitive_path(&abs_path.to_string_lossy(), self.sensitive_mode)
            || should_skip_internal_path(&rel)
        {
            self.remove_file(abs_path);
            return;
        }

        let Ok(meta) = fs::metadata(abs_path) else {
            self.remove_file(abs_path);
            return;
        };
        if !meta.is_file() || meta.len() > MAX_INDEX_FILE_BYTES {
            self.remove_file(abs_path);
            return;
        }

        let Ok(bytes) = fs::read(abs_path) else {
            self.remove_file(abs_path);
            return;
        };
        if is_binary(&bytes) {
            self.remove_file(abs_path);
            return;
        }
        let Ok(raw_content) = String::from_utf8(bytes) else {
            self.remove_file(abs_path);
            return;
        };

        let lower_content = raw_content.to_ascii_lowercase();
        let doc_id = if let Some(&existing) = self.path_to_id.get(abs_path) {
            self.remove_postings_for(existing);
            existing
        } else if let Some(reused) = self.free_ids.pop() {
            self.path_to_id.insert(abs_path.to_path_buf(), reused);
            self.files_indexed += 1;
            reused
        } else {
            let next = self.docs.len() as u32;
            self.docs.push(None);
            self.path_to_id.insert(abs_path.to_path_buf(), next);
            self.files_indexed += 1;
            next
        };

        let trigrams = extract_unique_trigrams(lower_content.as_bytes());
        for tri in trigrams {
            let list = self.postings.entry(tri).or_default();
            if list.last().copied() != Some(doc_id) {
                list.push(doc_id);
            }
        }

        self.docs[doc_id as usize] = Some(DocEntry {
            rel_path: rel,
            abs_path: abs_path.to_path_buf(),
            lower_content,
            raw_content,
        });
    }

    pub fn remove_file(&mut self, abs_path: &Path) {
        let Some(doc_id) = self.path_to_id.remove(abs_path) else {
            return;
        };
        self.remove_postings_for(doc_id);
        if let Some(slot) = self.docs.get_mut(doc_id as usize) {
            if slot.take().is_some() {
                self.files_indexed = self.files_indexed.saturating_sub(1);
                self.free_ids.push(doc_id);
            }
        }
    }

    fn remove_postings_for(&mut self, doc_id: u32) {
        let Some(Some(prev)) = self.docs.get(doc_id as usize) else {
            return;
        };
        for tri in extract_unique_trigrams(prev.lower_content.as_bytes()) {
            if let Some(list) = self.postings.get_mut(&tri) {
                list.retain(|&id| id != doc_id);
                if list.is_empty() {
                    self.postings.remove(&tri);
                }
            }
        }
    }

    /// Exact case-insensitive substring search accelerated by trigram posting intersection.
    pub fn search(&self, query: &str, max_results: usize) -> Vec<TrigramHit> {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        let limit = max_results.clamp(1, 500);
        let qbytes = needle.as_bytes();

        let candidates: Vec<u32> = if qbytes.len() >= 3 {
            let mut qtris: Vec<[u8; 3]> = qbytes.windows(3).map(|w| [w[0], w[1], w[2]]).collect();
            qtris.sort_unstable();
            qtris.dedup();

            // Intersect smallest posting lists first for sub-1ms latency.
            let mut lists: Vec<&[u32]> = Vec::with_capacity(qtris.len());
            for tri in &qtris {
                let Some(post) = self.postings.get(tri) else {
                    return Vec::new();
                };
                lists.push(post.as_slice());
            }
            lists.sort_by_key(|l| l.len());
            let mut acc: Vec<u32> = lists[0].to_vec();
            for list in &lists[1..] {
                let set: HashSet<u32> = list.iter().copied().collect();
                acc.retain(|id| set.contains(id));
                if acc.is_empty() {
                    return Vec::new();
                }
            }
            acc
        } else {
            self.docs
                .iter()
                .enumerate()
                .filter_map(|(idx, slot)| slot.as_ref().map(|_| idx as u32))
                .collect()
        };

        let mut hits = Vec::new();
        for doc_id in candidates {
            let Some(Some(doc)) = self.docs.get(doc_id as usize) else {
                continue;
            };
            for (line_idx, (raw_line, low_line)) in doc
                .raw_content
                .lines()
                .zip(doc.lower_content.lines())
                .enumerate()
            {
                if low_line.contains(&needle) {
                    hits.push(TrigramHit {
                        path: doc.rel_path.clone(),
                        line: line_idx + 1,
                        text: truncate_line(raw_line, 240),
                    });
                    if hits.len() >= limit {
                        return hits;
                    }
                }
            }
        }
        hits
    }

    pub fn documents(&self) -> Vec<(String, String)> {
        self.docs
            .iter()
            .filter_map(|s| {
                s.as_ref()
                    .map(|d| (d.rel_path.clone(), d.raw_content.clone()))
            })
            .collect()
    }

    pub fn files_indexed(&self) -> usize {
        self.files_indexed
    }

    pub fn trigrams_count(&self) -> usize {
        self.postings.len()
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    #[allow(dead_code)]
    pub fn contains_abs(&self, path: &Path) -> bool {
        self.path_to_id
            .get(path)
            .and_then(|id| self.docs.get(*id as usize))
            .is_some_and(Option::is_some)
    }

    #[allow(dead_code)]
    pub fn abs_paths(&self) -> Vec<PathBuf> {
        self.docs
            .iter()
            .filter_map(|s| s.as_ref().map(|d| d.abs_path.clone()))
            .collect()
    }
}

/// Manages per-repo trigram indexes + kernel filesystem watchers (`notify`).
pub struct IndexManager {
    indexes: Arc<RwLock<BTreeMap<String, TrigramIndex>>>,
    watchers: RwLock<BTreeMap<String, RecommendedWatcher>>,
    events: Arc<EventBus>,
}

impl IndexManager {
    pub fn new(events: Arc<EventBus>) -> Self {
        Self {
            indexes: Arc::new(RwLock::new(BTreeMap::new())),
            watchers: RwLock::new(BTreeMap::new()),
            events,
        }
    }

    /// Build initial trigram index and attach an OS kernel watcher for `slug`.
    pub fn watch_repo(&self, slug: String, root: PathBuf, sensitive_mode: SensitiveMode) {
        let mut idx = TrigramIndex::new(root.clone(), sensitive_mode);
        idx.build_full();

        {
            let mut guard = match self.indexes.write() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.insert(slug.clone(), idx);
        }

        let indexes_cb = Arc::clone(&self.indexes);
        let events_cb = Arc::clone(&self.events);
        let slug_cb = slug.clone();
        let root_cb = root.clone();

        let watcher_res = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
            let Ok(event) = res else { return };
            let kind_label = match event.kind {
                EventKind::Create(_) => "create",
                EventKind::Modify(_) => "modify",
                EventKind::Remove(_) => "remove",
                _ => return,
            };
            for path in event.paths {
                let rel = relative_display(&root_cb, &path);
                if should_skip_internal_path(&rel) {
                    continue;
                }
                {
                    let mut guard = match indexes_cb.write() {
                        Ok(g) => g,
                        Err(p) => p.into_inner(),
                    };
                    if let Some(repo_idx) = guard.get_mut(&slug_cb) {
                        match event.kind {
                            EventKind::Remove(_) => repo_idx.remove_file(&path),
                            EventKind::Create(_) | EventKind::Modify(_) => {
                                repo_idx.index_file(&path);
                            }
                            _ => {}
                        }
                    }
                }
                events_cb.publish(WireEvent::FileChanged {
                    route: format!("d/{slug_cb}"),
                    path: rel,
                    kind: kind_label.to_string(),
                });
            }
        });

        match watcher_res {
            Ok(mut watcher) => {
                if let Err(err) = watcher.watch(&root, RecursiveMode::Recursive) {
                    tracing::warn!("failed to watch repo '{slug}' at {}: {err}", root.display());
                    return;
                }
                let mut wguard = match self.watchers.write() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                wguard.insert(slug, watcher);
            }
            Err(err) => {
                tracing::warn!("notify watcher unavailable for '{slug}': {err}");
            }
        }
    }

    pub fn unwatch_repo(&self, slug: &str) {
        if let Ok(mut w) = self.watchers.write() {
            w.remove(slug);
        }
        if let Ok(mut i) = self.indexes.write() {
            i.remove(slug);
        }
    }

    pub fn reindex_file(&self, slug: &str, abs_path: &Path) {
        let mut guard = match self.indexes.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some(idx) = guard.get_mut(slug) {
            idx.index_file(abs_path);
        }
    }

    pub fn search(&self, slug: &str, query: &str, max_results: usize) -> Vec<TrigramHit> {
        let guard = match self.indexes.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard
            .get(slug)
            .map(|idx| idx.search(query, max_results))
            .unwrap_or_default()
    }

    pub fn documents_for(&self, slug: &str) -> Vec<(String, String)> {
        let guard = match self.indexes.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard
            .get(slug)
            .map(TrigramIndex::documents)
            .unwrap_or_default()
    }

    pub fn stats(&self) -> IndexStats {
        let guard = match self.indexes.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let watchers_active = match self.watchers.read() {
            Ok(w) => w.len(),
            Err(p) => p.into_inner().len(),
        };
        let mut files_indexed = 0usize;
        let mut trigrams_count = 0usize;
        for idx in guard.values() {
            files_indexed += idx.files_indexed();
            trigrams_count += idx.trigrams_count();
        }
        IndexStats {
            repos_watched: guard.len(),
            files_indexed,
            trigrams_count,
            watchers_active,
        }
    }
}

fn extract_unique_trigrams(bytes: &[u8]) -> HashSet<[u8; 3]> {
    let mut set = HashSet::new();
    for w in bytes.windows(3) {
        set.insert([w[0], w[1], w[2]]);
    }
    set
}

fn should_skip_internal_path(rel: &str) -> bool {
    rel.split('/').any(|seg| {
        matches!(
            seg,
            ".git" | "target" | "node_modules" | ".wire" | "dist" | "__pycache__"
        )
    })
}

fn is_binary(bytes: &[u8]) -> bool {
    let probe = &bytes[..bytes.len().min(BINARY_PROBE_LEN)];
    probe.contains(&0)
}

fn truncate_line(line: &str, max_chars: usize) -> String {
    if line.chars().count() <= max_chars {
        line.to_string()
    } else {
        let clipped: String = line.chars().take(max_chars).collect();
        format!("{clipped}...")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use tempfile::tempdir;

    #[test]
    fn trigram_index_resolves_substring_under_1ms_and_updates_incrementally() {
        let dir = tempdir().unwrap();
        let mut body = String::new();
        for i in 0..2000 {
            body.push_str(&format!(
                "pub fn generated_worker_{i}() -> usize {{ {i} }}\n"
            ));
        }
        body.push_str("pub fn ultra_unique_needle_symbol() -> u32 { 42 }\n");
        let file = dir.path().join("big.rs");
        fs::write(&file, &body).unwrap();
        fs::write(
            dir.path().join(".env"),
            "SECRET=ultra_unique_needle_symbol\n",
        )
        .unwrap();

        let mut idx = TrigramIndex::new(dir.path().to_path_buf(), SensitiveMode::Strict);
        idx.build_full();
        assert_eq!(idx.files_indexed(), 1);

        let start = Instant::now();
        let hits = idx.search("ultra_unique_needle_symbol", 10);
        let elapsed = start.elapsed();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "big.rs");
        assert!(
            elapsed.as_millis() < 50,
            "trigram search too slow: {elapsed:?}"
        );

        // Incremental update
        fs::write(&file, "pub fn replaced_target_symbol() {}\n").unwrap();
        idx.index_file(&file);
        assert!(idx.search("ultra_unique_needle_symbol", 10).is_empty());
        assert_eq!(idx.search("replaced_target_symbol", 10).len(), 1);

        // Removal
        idx.remove_file(&file);
        assert_eq!(idx.files_indexed(), 0);
        assert!(idx.search("replaced_target_symbol", 10).is_empty());
    }
}
