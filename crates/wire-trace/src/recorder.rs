//! Append-only `.wiretrace` JSONL recorder storing microsecond-accurate MCP spans.

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Mutex;

/// Single MCP tool invocation span recorded for latency flamegraphs & macro replay.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceSpan {
    pub seq: u64,
    pub timestamp: DateTime<Utc>,
    pub session_id: String,
    pub route: Option<String>,
    pub target_node: Option<String>,
    pub tool: String,
    pub args: Value,
    pub status: String,
    pub total_us: u64,
    pub auth_us: u64,
    pub guard_us: u64,
    pub exec_us: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub cache_hit: bool,
}

/// Lightweight summary returned by `GET /api/traces` and `wire trace list`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceSummary {
    pub session_id: String,
    pub span_count: usize,
    pub total_us: u64,
    pub avg_us: u64,
    pub cache_hits: usize,
    pub error_count: usize,
    pub last_timestamp: Option<DateTime<Utc>>,
    pub file_bytes: u64,
}

/// Thread-safe JSONL trace recorder persisting spans to `~/.wire/traces/<session_id>.wiretrace`.
#[derive(Clone)]
pub struct TraceRecorder {
    dir: PathBuf,
    seq: Arc<Mutex<u64>>,
    write_lock: Arc<Mutex<()>>,
}

impl TraceRecorder {
    /// Initialize a recorder storing `.wiretrace` files inside `traces_dir`.
    pub fn new(traces_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&traces_dir);
        Self {
            dir: traces_dir,
            seq: Arc::new(Mutex::new(0)),
            write_lock: Arc::new(Mutex::new(())),
        }
    }

    /// Return the directory where `.wiretrace` files live.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Append a span to its session `.wiretrace` JSONL file.
    pub async fn record(&self, mut span: TraceSpan) -> Result<()> {
        let safe_session = sanitize_id(&span.session_id);
        span.session_id = safe_session.clone();
        {
            let mut seq = self.seq.lock().await;
            *seq += 1;
            span.seq = *seq;
        }
        let line = serde_json::to_string(&span).context("serialize trace span")?;
        let path = self.dir.join(format!("{safe_session}.wiretrace"));

        let _guard = self.write_lock.lock().await;
        std::fs::create_dir_all(&self.dir)?;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("open trace file {}", path.display()))?;
        writeln!(file, "{line}")?;
        Ok(())
    }

    /// Load every span belonging to `session_id`.
    pub fn load_trace(&self, session_id: &str) -> Result<Vec<TraceSpan>> {
        let safe = sanitize_id(session_id);
        let path = self.dir.join(format!("{safe}.wiretrace"));
        if !path.exists() {
            return Ok(Vec::new());
        }
        let file = std::fs::File::open(&path)
            .with_context(|| format!("open trace {}", path.display()))?;
        let reader = std::io::BufReader::new(file);
        let mut spans = Vec::new();
        for line in reader.lines() {
            let line = line?;
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(span) = serde_json::from_str::<TraceSpan>(trimmed) {
                spans.push(span);
            }
        }
        Ok(spans)
    }

    /// Summarize all `.wiretrace` sessions newest-first.
    pub fn list_traces(&self) -> Result<Vec<TraceSummary>> {
        if !self.dir.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in std::fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("wiretrace") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let file_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let spans = self.load_trace(stem).unwrap_or_default();
            let total_us: u64 = spans.iter().map(|s| s.total_us).sum();
            let avg_us = if spans.is_empty() {
                0
            } else {
                total_us / spans.len() as u64
            };
            let cache_hits = spans.iter().filter(|s| s.cache_hit).count();
            let error_count = spans.iter().filter(|s| s.status != "ok").count();
            let last_timestamp = spans.last().map(|s| s.timestamp);
            out.push(TraceSummary {
                session_id: stem.to_string(),
                span_count: spans.len(),
                total_us,
                avg_us,
                cache_hits,
                error_count,
                last_timestamp,
                file_bytes,
            });
        }
        out.sort_by(|a, b| b.last_timestamp.cmp(&a.last_timestamp));
        Ok(out)
    }
}

fn sanitize_id(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(64)
        .collect();
    if cleaned.is_empty() {
        "default".to_string()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn records_lists_and_loads_wiretrace_jsonl() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let rec = TraceRecorder::new(tmp.path().to_path_buf());
        rec.record(TraceSpan {
            seq: 0,
            timestamp: Utc::now(),
            session_id: "sess-1".to_string(),
            route: Some("demo".to_string()),
            target_node: None,
            tool: "read_file".to_string(),
            args: serde_json::json!({ "path": "README.md" }),
            status: "ok".to_string(),
            total_us: 480,
            auth_us: 40,
            guard_us: 30,
            exec_us: 410,
            bytes_in: 32,
            bytes_out: 1024,
            cache_hit: true,
        })
        .await
        .expect("record");

        let list = rec.list_traces().expect("list");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].session_id, "sess-1");
        assert_eq!(list[0].cache_hits, 1);
        assert_eq!(list[0].total_us, 480);

        let loaded = rec.load_trace("sess-1").expect("load");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].seq, 1);
        assert_eq!(loaded[0].tool, "read_file");
    }
}
