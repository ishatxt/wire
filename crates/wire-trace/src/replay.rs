//! Deterministic trace replay with `--dry-run` preview and `--slug` override.

use crate::recorder::TraceSpan;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::future::Future;
use std::time::Instant;

/// Per-step outcome recorded during macro replay.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayStepResult {
    pub seq: u64,
    pub tool: String,
    pub route: Option<String>,
    pub dry_run: bool,
    pub status: String,
    pub original_us: u64,
    pub replay_us: u64,
    pub message: Option<String>,
}

/// Summary report returned after replaying a `.wiretrace` session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayReport {
    pub session_id: String,
    pub dry_run: bool,
    pub slug_override: Option<String>,
    pub steps_total: usize,
    pub steps_ok: usize,
    pub steps_failed: usize,
    pub total_original_us: u64,
    pub total_replay_us: u64,
    pub steps: Vec<ReplayStepResult>,
}

/// Replay a sequence of recorded spans through a caller-supplied async tool executor.
pub async fn replay_trace<F, Fut>(
    session_id: &str,
    spans: &[TraceSpan],
    dry_run: bool,
    slug_override: Option<&str>,
    mut exec: F,
) -> ReplayReport
where
    F: FnMut(Option<String>, String, Value) -> Fut,
    Fut: Future<Output = std::result::Result<(), String>>,
{
    let mut steps = Vec::with_capacity(spans.len());
    let mut steps_ok = 0usize;
    let mut steps_failed = 0usize;
    let mut total_original_us = 0u64;
    let mut total_replay_us = 0u64;

    for span in spans {
        let route = slug_override
            .map(|s| s.to_string())
            .or_else(|| span.route.clone());
        total_original_us += span.total_us;

        if dry_run {
            steps_ok += 1;
            steps.push(ReplayStepResult {
                seq: span.seq,
                tool: span.tool.clone(),
                route,
                dry_run: true,
                status: "dry_run".to_string(),
                original_us: span.total_us,
                replay_us: 0,
                message: Some("Planned execution skipped (--dry-run)".to_string()),
            });
            continue;
        }

        let started = Instant::now();
        let outcome = exec(route.clone(), span.tool.clone(), span.args.clone()).await;
        let elapsed_us = started.elapsed().as_micros() as u64;
        total_replay_us += elapsed_us;

        match outcome {
            Ok(()) => {
                steps_ok += 1;
                steps.push(ReplayStepResult {
                    seq: span.seq,
                    tool: span.tool.clone(),
                    route,
                    dry_run: false,
                    status: "ok".to_string(),
                    original_us: span.total_us,
                    replay_us: elapsed_us,
                    message: None,
                });
            }
            Err(err) => {
                steps_failed += 1;
                steps.push(ReplayStepResult {
                    seq: span.seq,
                    tool: span.tool.clone(),
                    route,
                    dry_run: false,
                    status: "error".to_string(),
                    original_us: span.total_us,
                    replay_us: elapsed_us,
                    message: Some(err),
                });
            }
        }
    }

    ReplayReport {
        session_id: session_id.to_string(),
        dry_run,
        slug_override: slug_override.map(|s| s.to_string()),
        steps_total: spans.len(),
        steps_ok,
        steps_failed,
        total_original_us,
        total_replay_us,
        steps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    #[tokio::test]
    async fn dry_run_and_slug_override_replay() {
        let spans = vec![TraceSpan {
            seq: 1,
            timestamp: Utc::now(),
            session_id: "macro-1".to_string(),
            route: Some("old-slug".to_string()),
            target_node: None,
            tool: "list_dir".to_string(),
            args: serde_json::json!({ "path": "." }),
            status: "ok".to_string(),
            total_us: 250,
            auth_us: 20,
            guard_us: 10,
            exec_us: 220,
            bytes_in: 12,
            bytes_out: 256,
            cache_hit: false,
        }];

        let dry = replay_trace("macro-1", &spans, true, Some("new-slug"), |_, _, _| async {
            panic!("executor must not run in dry-run")
        })
        .await;
        assert!(dry.dry_run);
        assert_eq!(dry.steps_ok, 1);
        assert_eq!(dry.steps[0].route.as_deref(), Some("new-slug"));

        let mut seen = Vec::new();
        let live = replay_trace("macro-1", &spans, false, Some("new-slug"), |r, t, _| {
            seen.push((r, t));
            async { Ok(()) }
        })
        .await;
        assert_eq!(live.steps_ok, 1);
        assert_eq!(live.steps_failed, 0);
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0.as_deref(), Some("new-slug"));
    }
}
