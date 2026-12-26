use crate::config::default_config_dir;
use crate::jail::normalize_display;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;
use uuid::Uuid;

const MAX_SNAPSHOTS: usize = 200;
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Error)]
pub enum UndoError {
    #[error("invalid snapshot id: {0}")]
    InvalidId(String),
    #[error("snapshot not found: {0}")]
    NotFound(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndoSnapshot {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    pub route: String,
    pub path: String,
    pub display_path: String,
    pub tool: String,
    pub existed: bool,
    pub content_hash: String,
    pub diff: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_content: Option<String>,
}

/// Metadata-only view returned to API listings and CLI summaries.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndoSnapshotSummary {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    pub route: String,
    pub path: String,
    pub display_path: String,
    pub tool: String,
    pub existed: bool,
    pub content_hash: String,
    pub diff: String,
    pub restored_action: String,
}

impl From<&UndoSnapshot> for UndoSnapshotSummary {
    fn from(s: &UndoSnapshot) -> Self {
        Self {
            id: s.id.clone(),
            timestamp: s.timestamp,
            route: s.route.clone(),
            path: s.path.clone(),
            display_path: s.display_path.clone(),
            tool: s.tool.clone(),
            existed: s.existed,
            content_hash: s.content_hash.clone(),
            diff: s.diff.clone(),
            restored_action: if s.existed {
                "restore".to_string()
            } else {
                "delete".to_string()
            },
        }
    }
}

#[derive(Debug, Clone)]
pub struct UndoStore {
    history_dir: PathBuf,
}

impl UndoStore {
    pub fn new(history_dir: PathBuf) -> Self {
        Self { history_dir }
    }

    pub fn default_store() -> Self {
        Self::new(default_config_dir().join("history"))
    }

    pub fn history_dir(&self) -> &Path {
        &self.history_dir
    }

    /// Record the previous state of `target_path` before a write or edit mutates disk.
    pub fn record_snapshot(
        &self,
        route: &str,
        target_path: &Path,
        display_path: &str,
        tool: &str,
        original_content: Option<&str>,
        diff: &str,
    ) -> Result<UndoSnapshot, UndoError> {
        fs::create_dir_all(&self.history_dir)?;

        let id = Uuid::new_v4().simple().to_string();
        let existed = original_content.is_some();
        let content_hash = sha256_hex(original_content.unwrap_or("").as_bytes());
        let snapshot = UndoSnapshot {
            id: id.clone(),
            timestamp: Utc::now(),
            route: route.to_string(),
            path: target_path.to_string_lossy().into_owned(),
            display_path: normalize_display(display_path),
            tool: tool.to_string(),
            existed,
            content_hash,
            diff: diff.to_string(),
            original_content: original_content.map(str::to_string),
        };

        let out_path = self.snapshot_path(&id)?;
        let json = serde_json::to_vec(&snapshot)?;
        write_atomic_sync(&out_path, &json)?;
        self.prune_old_snapshots();
        Ok(snapshot)
    }

    pub fn list_snapshots(&self) -> Result<Vec<UndoSnapshotSummary>, UndoError> {
        if !self.history_dir.exists() {
            return Ok(Vec::new());
        }

        let mut items: Vec<UndoSnapshot> = Vec::new();
        for entry in fs::read_dir(&self.history_dir)? {
            let Ok(entry) = entry else {
                continue;
            };
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            if let Ok(snap) = serde_json::from_slice::<UndoSnapshot>(&bytes) {
                items.push(snap);
            }
        }

        items.sort_by_key(|a| std::cmp::Reverse(a.timestamp));
        Ok(items.iter().map(UndoSnapshotSummary::from).collect())
    }

    pub fn count_snapshots(&self) -> usize {
        self.list_snapshots().map(|v| v.len()).unwrap_or(0)
    }

    pub fn get_snapshot(&self, id: &str) -> Result<UndoSnapshot, UndoError> {
        let path = self.snapshot_path(id)?;
        if !path.exists() {
            return Err(UndoError::NotFound(id.to_string()));
        }
        let bytes = fs::read(&path)?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// Atomically restore the file captured by `id`, or delete it if it was newly created.
    pub fn restore_snapshot(&self, id: &str) -> Result<UndoSnapshotSummary, UndoError> {
        let snap = self.get_snapshot(id)?;
        let target = PathBuf::from(&snap.path);

        if snap.existed {
            let content = snap.original_content.as_deref().unwrap_or("");
            if let Some(parent) = target.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }
            write_atomic_sync(&target, content.as_bytes())?;
        } else if target.exists() {
            fs::remove_file(&target)?;
        }

        Ok(UndoSnapshotSummary::from(&snap))
    }

    fn snapshot_path(&self, id: &str) -> Result<PathBuf, UndoError> {
        if !is_valid_snapshot_id(id) {
            return Err(UndoError::InvalidId(id.to_string()));
        }
        Ok(self.history_dir.join(format!("{id}.json")))
    }

    fn prune_old_snapshots(&self) {
        let Ok(entries) = fs::read_dir(&self.history_dir) else {
            return;
        };
        let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let modified = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            files.push((modified, path));
        }

        if files.len() <= MAX_SNAPSHOTS {
            return;
        }
        files.sort_by_key(|(t, _)| *t);
        let remove_count = files.len() - MAX_SNAPSHOTS;
        for (_, path) in files.into_iter().take(remove_count) {
            let _ = fs::remove_file(path);
        }
    }
}

fn is_valid_snapshot_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn write_atomic_sync(target: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".wire-undo-{}-{seq}.tmp", std::process::id()));

    let write_res = (|| -> Result<(), std::io::Error> {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn snapshot_and_restore_existing_file() {
        let dir = tempdir().unwrap();
        let store = UndoStore::new(dir.path().join("history"));
        let target = dir.path().join("note.txt");
        fs::write(&target, "original\n").unwrap();

        let snap = store
            .record_snapshot(
                "d/demo",
                &target,
                "note.txt",
                "edit_file",
                Some("original\n"),
                "--- a/note.txt\n+++ b/note.txt\n-original\n+updated\n",
            )
            .unwrap();

        fs::write(&target, "updated\n").unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "updated\n");

        store.restore_snapshot(&snap.id).unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "original\n");
    }

    #[test]
    fn snapshot_and_restore_newly_created_file_deletes_it() {
        let dir = tempdir().unwrap();
        let store = UndoStore::new(dir.path().join("history"));
        let target = dir.path().join("created.txt");

        let snap = store
            .record_snapshot(
                "global",
                &target,
                "created.txt",
                "write_file",
                None,
                "+hello\n",
            )
            .unwrap();

        fs::write(&target, "hello\n").unwrap();
        assert!(target.exists());

        store.restore_snapshot(&snap.id).unwrap();
        assert!(!target.exists());
    }

    #[test]
    fn rejects_path_traversal_snapshot_id() {
        let dir = tempdir().unwrap();
        let store = UndoStore::new(dir.path().join("history"));
        assert!(matches!(
            store.get_snapshot("../secret"),
            Err(UndoError::InvalidId(_))
        ));
    }
}
