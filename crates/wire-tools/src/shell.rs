use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::{broadcast, Mutex as AsyncMutex};
use uuid::Uuid;
use wire_core::{is_sensitive_env_key, redact_secrets, SensitiveMode};
use wire_sandbox::{apply_pre_exec_sandbox, attach_child_sandbox, SandboxConfig};

pub const DEFAULT_SHELL_TIMEOUT_SECS: u64 = 30;
pub const MAX_SHELL_TIMEOUT_SECS: u64 = 300;
pub const MAX_SHELL_OUTPUT_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone)]
pub struct ShellOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}

impl ShellOutput {
    pub fn format_text(&self) -> String {
        let mut out = format!("exit_code: {}", self.exit_code);
        if !self.stdout.is_empty() {
            out.push_str("\n--- stdout ---\n");
            let trimmed = crate::trim::trim_output(
                self.stdout.trim_end_matches('\n'),
                MAX_SHELL_OUTPUT_BYTES,
            );
            out.push_str(&trimmed);
        }
        if !self.stderr.is_empty() {
            out.push_str("\n--- stderr ---\n");
            let trimmed = crate::trim::trim_output(
                self.stderr.trim_end_matches('\n'),
                MAX_SHELL_OUTPUT_BYTES,
            );
            out.push_str(&trimmed);
        }
        if self.truncated {
            out.push_str("\n... [output capped to 16 KiB]");
        }
        out
    }
}

struct WarmShell {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    stderr: BufReader<ChildStderr>,
    alive: bool,
    cwd: String,
    sensitive_mode: SensitiveMode,
    sandbox: bool,
    output_tx: broadcast::Sender<String>,
}

impl WarmShell {
    fn spawn(
        cwd: &Path,
        sensitive_mode: SensitiveMode,
        sandbox: bool,
        output_tx: broadcast::Sender<String>,
    ) -> Result<Self, std::io::Error> {
        let mut cmd = build_shell_command();
        cmd.current_dir(cwd)
            .stdin(Stdio::piped())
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
        let _pre_report = apply_pre_exec_sandbox(&mut cmd, &sandbox_cfg);

        let mut child = cmd.spawn()?;
        let _post_report = attach_child_sandbox(&child, &sandbox_cfg);
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::other("failed to capture shell stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| std::io::Error::other("failed to capture shell stdout"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| std::io::Error::other("failed to capture shell stderr"))?;

        Ok(Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            stderr: BufReader::new(stderr),
            alive: true,
            cwd: cwd.to_string_lossy().into_owned(),
            sensitive_mode,
            sandbox,
            output_tx,
        })
    }

    async fn exec(&mut self, command: &str, timeout_secs: u64) -> Result<ShellOutput, String> {
        let token = Uuid::new_v4().simple().to_string();
        let payload = format_wrapped_command(command, &token);

        let run_fut = async {
            self.stdin
                .write_all(payload.as_bytes())
                .await
                .map_err(|e| format!("failed to write to warm shell: {e}"))?;
            self.stdin
                .flush()
                .await
                .map_err(|e| format!("failed to flush warm shell: {e}"))?;

            let _ = self.output_tx.send(format!("$ {command}\n"));
            let (out_res, err_res) = tokio::join!(
                read_until_sentinel(&mut self.stdout, &token, &self.output_tx),
                read_until_sentinel(&mut self.stderr, &token, &self.output_tx),
            );
            Ok::<_, String>((out_res, err_res))
        };

        let result = tokio::time::timeout(Duration::from_secs(timeout_secs), run_fut).await;
        match result {
            Err(_) => {
                self.alive = false;
                let _ = self.child.kill().await;
                Err(format!("command timed out after {timeout_secs}s"))
            }
            Ok(Err(err)) => {
                self.alive = false;
                let _ = self.child.kill().await;
                Err(err)
            }
            Ok(Ok(((stdout_raw, out_code, out_eof), (stderr_raw, _err_code, err_eof)))) => {
                if out_eof || err_eof {
                    self.alive = false;
                }
                let (stdout_cap, out_trunc) =
                    truncate_tail_utf8(&stdout_raw, MAX_SHELL_OUTPUT_BYTES);
                let (stderr_cap, err_trunc) =
                    truncate_tail_utf8(&stderr_raw, MAX_SHELL_OUTPUT_BYTES);
                let mode = self.sensitive_mode;
                Ok(ShellOutput {
                    exit_code: out_code.unwrap_or(-1),
                    stdout: redact_secrets(stdout_cap, mode),
                    stderr: redact_secrets(stderr_cap, mode),
                    truncated: out_trunc || err_trunc,
                })
            }
        }
    }

    async fn kill(&mut self) {
        self.alive = false;
        let _ = self.child.kill().await;
    }
}

#[derive(Default)]
pub struct WarmShellPool {
    shells: StdMutex<HashMap<String, Arc<AsyncMutex<WarmShell>>>>,
    streams: StdMutex<HashMap<String, broadcast::Sender<String>>>,
    takeovers: StdMutex<HashMap<String, bool>>,
}

impl WarmShellPool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active_count(&self) -> usize {
        let guard = match self.shells.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.len()
    }

    /// Subscribe to live stdout/stderr frames for a jail slug.
    pub fn subscribe_output(&self, key: &str) -> broadcast::Receiver<String> {
        self.sender_for(key).subscribe()
    }

    /// Toggle human terminal takeover for `key`. When `true`, AI `run_shell` calls pause/reject.
    pub fn set_takeover(&self, key: &str, active: bool) {
        let mut guard = match self.takeovers.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.insert(key.to_string(), active);
        let msg = if active {
            "[wire] human takeover ACTIVE — AI shell commands paused\n"
        } else {
            "[wire] handed back to AI — shell resumed\n"
        };
        let _ = self.sender_for(key).send(msg.to_string());
    }

    /// Return whether a human operator currently holds takeover for `key`.
    pub fn is_takeover(&self, key: &str) -> bool {
        let guard = match self.takeovers.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard.get(key).unwrap_or(&false)
    }

    /// Inject a raw operator command line into the warm shell stdin and stream output.
    pub async fn inject_stdin(
        &self,
        key: &str,
        cwd: &Path,
        line: &str,
        sensitive_mode: SensitiveMode,
        sandbox: bool,
    ) -> Result<ShellOutput, String> {
        let shell_arc = self.get_or_spawn(key, cwd, sensitive_mode, sandbox)?;
        let mut shell = shell_arc.lock().await;
        shell.exec(line, DEFAULT_SHELL_TIMEOUT_SECS).await
    }

    fn sender_for(&self, key: &str) -> broadcast::Sender<String> {
        let mut guard = match self.streams.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard
            .entry(key.to_string())
            .or_insert_with(|| broadcast::channel(256).0)
            .clone()
    }

    pub async fn run(
        &self,
        key: &str,
        cwd: &Path,
        command: &str,
        timeout_secs: Option<u64>,
        sensitive_mode: SensitiveMode,
    ) -> Result<ShellOutput, String> {
        self.run_with_sandbox(key, cwd, command, timeout_secs, sensitive_mode, false)
            .await
    }

    pub async fn run_with_sandbox(
        &self,
        key: &str,
        cwd: &Path,
        command: &str,
        timeout_secs: Option<u64>,
        sensitive_mode: SensitiveMode,
        sandbox: bool,
    ) -> Result<ShellOutput, String> {
        if self.is_takeover(key) {
            return Err(
                "human operator has taken over this terminal; wait until control is handed back"
                    .to_string(),
            );
        }

        let timeout = timeout_secs
            .unwrap_or(DEFAULT_SHELL_TIMEOUT_SECS)
            .clamp(1, MAX_SHELL_TIMEOUT_SECS);
        let cwd_str = cwd.to_string_lossy().into_owned();

        let shell_arc = self.get_or_spawn(key, cwd, sensitive_mode, sandbox)?;
        let mut shell = shell_arc.lock().await;

        if !shell.alive
            || shell.cwd != cwd_str
            || shell.sensitive_mode != sensitive_mode
            || shell.sandbox != sandbox
        {
            shell.kill().await;
            let tx = self.sender_for(key);
            *shell = WarmShell::spawn(cwd, sensitive_mode, sandbox, tx)
                .map_err(|e| format!("failed to respawn warm shell: {e}"))?;
        }

        let res = shell.exec(command, timeout).await;
        if !shell.alive || res.is_err() {
            drop(shell);
            if let Ok(mut guard) = self.shells.lock() {
                guard.remove(key);
            }
        }
        res
    }

    fn get_or_spawn(
        &self,
        key: &str,
        cwd: &Path,
        sensitive_mode: SensitiveMode,
        sandbox: bool,
    ) -> Result<Arc<AsyncMutex<WarmShell>>, String> {
        {
            let guard = match self.shells.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if let Some(existing) = guard.get(key) {
                return Ok(Arc::clone(existing));
            }
        }

        let tx = self.sender_for(key);
        let shell = WarmShell::spawn(cwd, sensitive_mode, sandbox, tx)
            .map_err(|e| format!("failed to spawn warm shell: {e}"))?;
        let arc = Arc::new(AsyncMutex::new(shell));

        let mut guard = match self.shells.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        Ok(Arc::clone(guard.entry(key.to_string()).or_insert(arc)))
    }

    /// Immediately terminate every active warm shell (used by Panic Lock and shutdown).
    pub async fn kill_all(&self) {
        let drained: Vec<Arc<AsyncMutex<WarmShell>>> = {
            let mut guard = match self.shells.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.drain().map(|(_, v)| v).collect()
        };

        for shell_arc in drained {
            let mut shell = shell_arc.lock().await;
            shell.kill().await;
        }
    }
}

#[cfg(unix)]
fn build_shell_command() -> Command {
    let mut cmd = if Path::new("/bin/bash").exists() {
        Command::new("/bin/bash")
    } else {
        Command::new("/bin/sh")
    };
    cmd.arg("-s");
    cmd
}

#[cfg(windows)]
fn build_shell_command() -> Command {
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", "-"]);
    cmd
}

#[cfg(unix)]
fn format_wrapped_command(command: &str, token: &str) -> String {
    format!(
        "{{\n{command}\n}}\n__wire_rc=$?\nprintf '\\n__WIRE_EXIT_{token}_%d__\\n' \"$__wire_rc\"\nprintf '\\n__WIRE_EXIT_{token}_%d__\\n' \"$__wire_rc\" >&2\n"
    )
}

#[cfg(windows)]
fn format_wrapped_command(command: &str, token: &str) -> String {
    format!(
        "try {{ {command} }} catch {{ [Console]::Error.WriteLine($_.Exception.Message) }}\n$__wire_rc = if ($LASTEXITCODE -is [int]) {{ $LASTEXITCODE }} else {{ if ($?) {{ 0 }} else {{ 1 }} }}\n[Console]::Out.WriteLine(\"`n__WIRE_EXIT_{token}_$($__wire_rc)__\")\n[Console]::Error.WriteLine(\"`n__WIRE_EXIT_{token}_$($__wire_rc)__\")\n$global:LASTEXITCODE = 0\n"
    )
}

/// Parse `__WIRE_EXIT_<token>_<exit_code>__` marker lines emitted by the warm shell wrapper.
pub fn parse_sentinel_line(line: &str, token: &str) -> Option<i32> {
    let trimmed = line.trim();
    let prefix = format!("__WIRE_EXIT_{token}_");
    let rest = trimmed.strip_prefix(&prefix)?;
    let code_str = rest.strip_suffix("__")?;
    code_str.parse::<i32>().ok()
}

async fn read_until_sentinel<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
    token: &str,
    output_tx: &broadcast::Sender<String>,
) -> (String, Option<i32>, bool) {
    let mut buf = String::new();
    let mut line = String::new();

    loop {
        line.clear();
        match reader.read_line(&mut line).await {
            Ok(0) => return (buf, None, true),
            Ok(_) => {
                if let Some(code) = parse_sentinel_line(&line, token) {
                    return (buf, Some(code), false);
                }
                let _ = output_tx.send(line.clone());
                buf.push_str(&line);
                // Keep memory bounded even for runaway output before capping to final 16 KiB.
                if buf.len() > MAX_SHELL_OUTPUT_BYTES * 4 {
                    let keep_from =
                        find_char_boundary(&buf, buf.len() - MAX_SHELL_OUTPUT_BYTES * 2);
                    buf.drain(..keep_from);
                }
            }
            Err(_) => return (buf, None, true),
        }
    }
}

/// Keep the trailing `max_bytes` of a UTF-8 string without splitting a multi-byte character.
pub fn truncate_tail_utf8(s: &str, max_bytes: usize) -> (&str, bool) {
    if s.len() <= max_bytes {
        return (s, false);
    }
    let start = find_char_boundary(s, s.len() - max_bytes);
    (&s[start..], true)
}

fn find_char_boundary(s: &str, mut idx: usize) -> usize {
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use tempfile::tempdir;

    #[test]
    fn parses_sentinel_exit_codes() {
        assert_eq!(
            parse_sentinel_line("__WIRE_EXIT_abc123_0__\n", "abc123"),
            Some(0)
        );
        assert_eq!(
            parse_sentinel_line("  __WIRE_EXIT_abc123_42__\r\n", "abc123"),
            Some(42)
        );
        assert_eq!(parse_sentinel_line("__WIRE_EXIT_other_0__", "abc123"), None);
        assert_eq!(parse_sentinel_line("normal output line", "abc123"), None);
    }

    #[test]
    fn tail_truncation_keeps_valid_utf8() {
        let s = "hello 🚀 world";
        let (tail, truncated) = truncate_tail_utf8(s, 7);
        assert!(truncated);
        assert!(tail.ends_with("world"));
        assert!(!truncate_tail_utf8("short", 100).1);
    }

    #[tokio::test]
    async fn warm_shell_respects_cwd_and_reuses_process() {
        let dir = tempdir().unwrap();
        let pool = WarmShellPool::new();
        let cmd = if cfg!(windows) {
            "Get-Location | Select-Object -ExpandProperty Path"
        } else {
            "pwd"
        };

        let first = pool
            .run("repo", dir.path(), cmd, Some(10), SensitiveMode::Strict)
            .await
            .unwrap();
        assert_eq!(first.exit_code, 0);
        let canon = std::fs::canonicalize(dir.path()).unwrap();
        let dir_name = canon.file_name().unwrap().to_string_lossy().into_owned();
        assert!(first.stdout.trim().contains(&dir_name));

        let start = Instant::now();
        let second = pool
            .run(
                "repo",
                dir.path(),
                "echo warm_ok",
                Some(10),
                SensitiveMode::Strict,
            )
            .await
            .unwrap();
        let elapsed = start.elapsed();
        assert_eq!(second.exit_code, 0);
        assert!(second.stdout.contains("warm_ok"));
        assert_eq!(pool.active_count(), 1);
        // Generous upper bound for busy CI runners while verifying warm reuse stays fast.
        assert!(elapsed < Duration::from_secs(2));

        pool.kill_all().await;
        assert_eq!(pool.active_count(), 0);
    }
}
