use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{oneshot, RwLock};
use uuid::Uuid;
use wire_core::{is_sensitive_env_key, redact_secrets, EventBus, SensitiveMode, WireEvent};
use wire_sandbox::{apply_pre_exec_sandbox, attach_child_sandbox, SandboxConfig};

pub const MAX_TASK_LINES: usize = 500;
const MAX_TASK_HISTORY: usize = 100;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TaskStatus {
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl TaskStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaskStatus::Running => "running",
            TaskStatus::Completed => "completed",
            TaskStatus::Failed => "failed",
            TaskStatus::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskView {
    pub id: String,
    pub slug: String,
    pub command: String,
    pub status: TaskStatus,
    pub started_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    pub elapsed_secs: u64,
    pub output_lines: usize,
    pub output: Vec<String>,
}

struct TaskRecord {
    id: String,
    slug: String,
    command: String,
    status: TaskStatus,
    started_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
    exit_code: Option<i32>,
    lines: VecDeque<String>,
    cancel_tx: Option<oneshot::Sender<()>>,
}

impl TaskRecord {
    fn to_view(&self, tail_lines: usize) -> TaskView {
        let end = self.finished_at.unwrap_or_else(Utc::now);
        let elapsed_secs = (end - self.started_at).num_seconds().max(0) as u64;
        let skip = self.lines.len().saturating_sub(tail_lines);
        let output: Vec<String> = self.lines.iter().skip(skip).cloned().collect();
        TaskView {
            id: self.id.clone(),
            slug: self.slug.clone(),
            command: self.command.clone(),
            status: self.status,
            started_at: self.started_at,
            finished_at: self.finished_at,
            exit_code: self.exit_code,
            elapsed_secs,
            output_lines: self.lines.len(),
            output,
        }
    }
}

pub struct TaskManager {
    tasks: Arc<RwLock<HashMap<String, TaskRecord>>>,
    events: Arc<EventBus>,
}

impl TaskManager {
    pub fn new(events: Arc<EventBus>) -> Self {
        Self {
            tasks: Arc::new(RwLock::new(HashMap::new())),
            events,
        }
    }

    pub async fn spawn_task(
        &self,
        slug: &str,
        cwd: &Path,
        command: &str,
        sensitive_mode: SensitiveMode,
    ) -> Result<String, String> {
        self.spawn_task_with_sandbox(slug, cwd, command, sensitive_mode, false)
            .await
    }

    pub async fn spawn_task_with_sandbox(
        &self,
        slug: &str,
        cwd: &Path,
        command: &str,
        sensitive_mode: SensitiveMode,
        sandbox: bool,
    ) -> Result<String, String> {
        let mut cmd = build_os_shell_command(command);
        cmd.current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        if sensitive_mode == SensitiveMode::Strict {
            for (k, _) in std::env::vars() {
                if is_sensitive_env_key(&k) {
                    cmd.env_remove(&k);
                }
            }
        }

        let sandbox_cfg = SandboxConfig::for_root(cwd, sandbox);
        let _pre = apply_pre_exec_sandbox(&mut cmd, &sandbox_cfg);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to spawn task: {e}"))?;
        let _post = attach_child_sandbox(&child, &sandbox_cfg);
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let id = Uuid::new_v4().simple().to_string();
        let (cancel_tx, cancel_rx) = oneshot::channel::<()>();

        {
            let mut guard = self.tasks.write().await;
            prune_finished(&mut guard);
            guard.insert(
                id.clone(),
                TaskRecord {
                    id: id.clone(),
                    slug: slug.to_string(),
                    command: command.to_string(),
                    status: TaskStatus::Running,
                    started_at: Utc::now(),
                    finished_at: None,
                    exit_code: None,
                    lines: VecDeque::with_capacity(64),
                    cancel_tx: Some(cancel_tx),
                },
            );
        }

        self.events.publish(WireEvent::TaskStarted {
            id: id.clone(),
            slug: slug.to_string(),
            command: command.to_string(),
        });

        let tasks_out = Arc::clone(&self.tasks);
        let events_out = Arc::clone(&self.events);
        let id_out = id.clone();
        let out_handle = stdout.map(|pipe| {
            tokio::spawn(async move {
                pump_stream(pipe, tasks_out, events_out, id_out, sensitive_mode, false).await;
            })
        });

        let tasks_err = Arc::clone(&self.tasks);
        let events_err = Arc::clone(&self.events);
        let id_err = id.clone();
        let err_handle = stderr.map(|pipe| {
            tokio::spawn(async move {
                pump_stream(pipe, tasks_err, events_err, id_err, sensitive_mode, true).await;
            })
        });

        let tasks_wait = Arc::clone(&self.tasks);
        let events_wait = Arc::clone(&self.events);
        let id_wait = id.clone();
        tokio::spawn(async move {
            let mut cancelled = false;
            let exit_code = tokio::select! {
                status = child.wait() => {
                    status.ok().and_then(|s| s.code())
                }
                _ = cancel_rx => {
                    cancelled = true;
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    None
                }
            };

            if let Some(h) = out_handle {
                let _ = h.await;
            }
            if let Some(h) = err_handle {
                let _ = h.await;
            }

            let final_status = if cancelled {
                TaskStatus::Cancelled
            } else if exit_code == Some(0) {
                TaskStatus::Completed
            } else {
                TaskStatus::Failed
            };

            {
                let mut guard = tasks_wait.write().await;
                if let Some(rec) = guard.get_mut(&id_wait) {
                    rec.status = final_status;
                    rec.finished_at = Some(Utc::now());
                    rec.exit_code = exit_code;
                    rec.cancel_tx = None;
                }
            }

            events_wait.publish(WireEvent::TaskFinished {
                id: id_wait,
                status: final_status.as_str().to_string(),
                exit_code,
            });
        });

        Ok(id)
    }

    pub async fn status(&self, task_id: &str, tail_lines: Option<usize>) -> Option<TaskView> {
        let tail = tail_lines.unwrap_or(100).clamp(1, MAX_TASK_LINES);
        let guard = self.tasks.read().await;
        guard.get(task_id).map(|rec| rec.to_view(tail))
    }

    pub async fn list_tasks(&self) -> Vec<TaskView> {
        let guard = self.tasks.read().await;
        let mut views: Vec<TaskView> = guard.values().map(|r| r.to_view(100)).collect();
        views.sort_by_key(|a| std::cmp::Reverse(a.started_at));
        views
    }

    pub async fn running_count(&self) -> usize {
        let guard = self.tasks.read().await;
        guard
            .values()
            .filter(|r| r.status == TaskStatus::Running)
            .count()
    }

    pub async fn cancel(&self, task_id: &str) -> Result<TaskStatus, String> {
        let tx = {
            let mut guard = self.tasks.write().await;
            let Some(rec) = guard.get_mut(task_id) else {
                return Err(format!("task not found: {task_id}"));
            };
            if rec.status != TaskStatus::Running {
                return Ok(rec.status);
            }
            rec.status = TaskStatus::Cancelled;
            rec.finished_at = Some(Utc::now());
            rec.cancel_tx.take()
        };

        if let Some(sender) = tx {
            let _ = sender.send(());
        }
        Ok(TaskStatus::Cancelled)
    }

    /// Immediately kill every running background task (used by Panic Kill-Switch).
    pub async fn cancel_all(&self) {
        let senders: Vec<oneshot::Sender<()>> = {
            let mut guard = self.tasks.write().await;
            let now = Utc::now();
            let mut out = Vec::new();
            for rec in guard.values_mut() {
                if rec.status == TaskStatus::Running {
                    rec.status = TaskStatus::Cancelled;
                    rec.finished_at = Some(now);
                    if let Some(tx) = rec.cancel_tx.take() {
                        out.push(tx);
                    }
                }
            }
            out
        };

        for tx in senders {
            let _ = tx.send(());
        }
    }
}

async fn pump_stream<R: tokio::io::AsyncRead + Unpin>(
    pipe: R,
    tasks: Arc<RwLock<HashMap<String, TaskRecord>>>,
    events: Arc<EventBus>,
    task_id: String,
    mode: SensitiveMode,
    is_stderr: bool,
) {
    let mut lines = BufReader::new(pipe).lines();
    while let Ok(Some(raw)) = lines.next_line().await {
        let cleaned = redact_secrets(&raw, mode);
        let formatted = if is_stderr {
            format!("[stderr] {cleaned}")
        } else {
            cleaned
        };

        {
            let mut guard = tasks.write().await;
            if let Some(rec) = guard.get_mut(&task_id) {
                if rec.lines.len() >= MAX_TASK_LINES {
                    rec.lines.pop_front();
                }
                rec.lines.push_back(formatted.clone());
            } else {
                break;
            }
        }

        events.publish(WireEvent::TaskOutput {
            id: task_id.clone(),
            line: formatted,
        });
    }
}

fn prune_finished(tasks: &mut HashMap<String, TaskRecord>) {
    if tasks.len() < MAX_TASK_HISTORY {
        return;
    }
    let mut finished: Vec<(DateTime<Utc>, String)> = tasks
        .values()
        .filter(|r| r.status != TaskStatus::Running)
        .map(|r| (r.finished_at.unwrap_or(r.started_at), r.id.clone()))
        .collect();
    finished.sort_by_key(|(ts, _)| *ts);
    let drop_n = (tasks.len() + 1).saturating_sub(MAX_TASK_HISTORY);
    for (_, id) in finished.into_iter().take(drop_n) {
        tasks.remove(&id);
    }
}

#[cfg(unix)]
fn build_os_shell_command(command: &str) -> Command {
    let mut cmd = if Path::new("/bin/bash").exists() {
        Command::new("/bin/bash")
    } else {
        Command::new("/bin/sh")
    };
    cmd.arg("-c").arg(command);
    cmd
}

#[cfg(windows)]
fn build_os_shell_command(command: &str) -> Command {
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        command,
    ]);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tempfile::tempdir;

    #[tokio::test]
    async fn spawns_captures_output_and_completes() {
        let dir = tempdir().unwrap();
        let events = Arc::new(EventBus::new());
        let mgr = TaskManager::new(events);

        let cmd = if cfg!(windows) {
            "echo task_line_1; echo task_line_2"
        } else {
            "echo task_line_1 && echo task_line_2"
        };
        let id = mgr
            .spawn_task("test", dir.path(), cmd, SensitiveMode::Strict)
            .await
            .unwrap();

        let mut finished = false;
        for _ in 0..50 {
            if let Some(view) = mgr.status(&id, Some(20)).await {
                if view.status == TaskStatus::Completed {
                    assert!(view.output.iter().any(|l| l.contains("task_line_1")));
                    assert!(view.output.iter().any(|l| l.contains("task_line_2")));
                    assert_eq!(view.exit_code, Some(0));
                    finished = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(finished, "task did not complete in time");
    }

    #[tokio::test]
    async fn cancels_long_running_task() {
        let dir = tempdir().unwrap();
        let events = Arc::new(EventBus::new());
        let mgr = TaskManager::new(events);

        let cmd = if cfg!(windows) {
            "Start-Sleep -Seconds 30"
        } else {
            "sleep 30"
        };
        let id = mgr
            .spawn_task("test", dir.path(), cmd, SensitiveMode::Strict)
            .await
            .unwrap();

        assert_eq!(mgr.running_count().await, 1);
        let status = mgr.cancel(&id).await.unwrap();
        assert_eq!(status, TaskStatus::Cancelled);

        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(mgr.running_count().await, 0);
    }
}
