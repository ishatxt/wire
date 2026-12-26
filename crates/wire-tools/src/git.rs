use crate::trim::trim_output;
use crate::{ToolContext, ToolError, ToolOutcome};
use std::path::Path;
use std::process::Stdio;
use tokio::process::Command;
use wire_core::{redact_secrets, SensitiveMode};

const MAX_GIT_OUTPUT_BYTES: usize = 24 * 1024;

#[derive(Debug, Clone)]
pub struct GitOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

async fn run_git(
    cwd: &Path,
    args: &[String],
    sensitive_mode: SensitiveMode,
) -> Result<GitOutput, ToolError> {
    let mut cmd = Command::new("git");
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("GIT_TERMINAL_PROMPT", "0");

    let output = cmd.output().await.map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            ToolError::Internal("git binary not found on PATH".to_string())
        } else {
            ToolError::Io(err)
        }
    })?;

    let mut stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let mut stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    stdout = redact_secrets(&stdout, sensitive_mode);
    stderr = redact_secrets(&stderr, sensitive_mode);

    Ok(GitOutput {
        stdout: trim_output(&stdout, MAX_GIT_OUTPUT_BYTES),
        stderr: trim_output(&stderr, 4 * 1024),
        exit_code: output.status.code().unwrap_or(-1),
    })
}

fn validate_safe_ref_or_path(raw: &str, label: &str) -> Result<(), ToolError> {
    if raw.trim().is_empty() {
        return Err(ToolError::InvalidInput(format!(
            "{label} must not be empty"
        )));
    }
    if raw.starts_with('-') {
        return Err(ToolError::InvalidInput(format!(
            "{label} must not start with '-': {raw}"
        )));
    }
    if raw.contains('\0') {
        return Err(ToolError::InvalidInput(format!(
            "{label} must not contain null bytes"
        )));
    }
    Ok(())
}

/// Inspect message & paths for forbidden commit flags (`--amend`, `--force`, `-f`, `--no-verify`).
pub fn validate_commit_args(message: &str, paths: &[String]) -> Result<(), ToolError> {
    if message.trim().is_empty() {
        return Err(ToolError::InvalidInput(
            "commit message must not be empty".to_string(),
        ));
    }
    let lowered = message.to_ascii_lowercase();
    for forbidden in ["--amend", "--force", "--no-verify"] {
        if lowered.starts_with(forbidden) {
            return Err(ToolError::Denied(format!(
                "flag '{forbidden}' is strictly blocked in git_commit"
            )));
        }
    }
    for p in paths {
        let lower_p = p.trim().to_ascii_lowercase();
        if matches!(
            lower_p.as_str(),
            "--amend" | "--force" | "-f" | "--no-verify" | "-n"
        ) || p.trim().starts_with('-')
        {
            return Err(ToolError::Denied(format!(
                "git flag '{p}' is strictly blocked in git_commit paths"
            )));
        }
        validate_safe_ref_or_path(p, "path")?;
    }
    Ok(())
}

/// `git_status` — compact branch, ahead/behind, staged/unstaged/untracked summary.
pub async fn git_status(ctx: &ToolContext) -> Result<ToolOutcome, ToolError> {
    let cwd = ctx.scope.resolve(".")?;
    let args = vec![
        "status".to_string(),
        "--short".to_string(),
        "--branch".to_string(),
        "--untracked-files=normal".to_string(),
    ];
    let out = run_git(&cwd, &args, ctx.sensitive_mode).await?;
    if out.exit_code != 0 {
        return Err(ToolError::Internal(format!(
            "git status failed (exit {}): {}",
            out.exit_code,
            out.stderr.trim()
        )));
    }
    let text = if out.stdout.trim().is_empty() {
        "clean working tree".to_string()
    } else {
        out.stdout.trim_end().to_string()
    };
    Ok(ToolOutcome {
        text,
        path: Some(".".to_string()),
        snapshot_id: None,
        diff: None,
        cache_hit: false,
    })
}

/// `git_diff` — optional `staged` and `path`, trimmed cleanly with `trim_output`.
pub async fn git_diff(
    ctx: &ToolContext,
    staged: bool,
    path: Option<&str>,
) -> Result<ToolOutcome, ToolError> {
    let cwd = ctx.scope.resolve(".")?;
    let mut args = vec!["diff".to_string(), "--no-color".to_string()];
    if staged {
        args.push("--cached".to_string());
    }
    if let Some(p) = path {
        validate_safe_ref_or_path(p, "path")?;
        let _ = ctx.scope.resolve(p)?;
        args.push("--".to_string());
        args.push(p.to_string());
    }

    let out = run_git(&cwd, &args, ctx.sensitive_mode).await?;
    if out.exit_code != 0 {
        return Err(ToolError::Internal(format!(
            "git diff failed (exit {}): {}",
            out.exit_code,
            out.stderr.trim()
        )));
    }
    let diff_text = out.stdout.trim_end().to_string();
    let display = if diff_text.is_empty() {
        if staged {
            "no staged changes".to_string()
        } else {
            "no unstaged changes".to_string()
        }
    } else {
        diff_text.clone()
    };
    Ok(ToolOutcome {
        text: display,
        path: path.map(str::to_string).or_else(|| Some(".".to_string())),
        snapshot_id: None,
        diff: if diff_text.is_empty() {
            None
        } else {
            Some(diff_text)
        },
        cache_hit: false,
    })
}

/// `git_branch` — list branches, or create/switch branch (write gated in read_only/guarded).
pub async fn git_branch(
    ctx: &ToolContext,
    name: Option<&str>,
    create: bool,
) -> Result<ToolOutcome, ToolError> {
    let cwd = ctx.scope.resolve(".")?;
    let Some(branch_name) = name.map(str::trim).filter(|s| !s.is_empty()) else {
        let args = vec![
            "branch".to_string(),
            "--list".to_string(),
            "-vv".to_string(),
            "--no-color".to_string(),
        ];
        let out = run_git(&cwd, &args, ctx.sensitive_mode).await?;
        if out.exit_code != 0 {
            return Err(ToolError::Internal(format!(
                "git branch failed (exit {}): {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        return Ok(ToolOutcome {
            text: out.stdout.trim_end().to_string(),
            path: None,
            snapshot_id: None,
            diff: None,
            cache_hit: false,
        });
    };

    if ctx.read_only {
        return Err(ToolError::ReadOnly);
    }
    validate_safe_ref_or_path(branch_name, "branch")?;

    let action = if create {
        format!("Create and switch to branch '{branch_name}'")
    } else {
        format!("Switch to branch '{branch_name}'")
    };
    if let Some(guard) = &ctx.guard {
        guard
            .request_approval("git_branch", &ctx.route_label, branch_name, "", &action)
            .await
            .map_err(ToolError::Denied)?;
    }

    let args = if create {
        vec![
            "checkout".to_string(),
            "-b".to_string(),
            branch_name.to_string(),
        ]
    } else {
        vec!["checkout".to_string(), branch_name.to_string()]
    };
    let out = run_git(&cwd, &args, ctx.sensitive_mode).await?;
    if out.exit_code != 0 {
        return Err(ToolError::Internal(format!(
            "git branch switch failed (exit {}): {}",
            out.exit_code,
            out.stderr.trim()
        )));
    }
    let summary = format!("{}\n{}", out.stdout.trim_end(), out.stderr.trim_end())
        .trim()
        .to_string();
    Ok(ToolOutcome {
        text: if summary.is_empty() {
            format!("switched to branch '{branch_name}'")
        } else {
            summary
        },
        path: Some(branch_name.to_string()),
        snapshot_id: None,
        diff: None,
        cache_hit: false,
    })
}

/// `git_commit` — stage specified paths (or `.`) and commit; blocks `--amend` and `--force`.
pub async fn git_commit(
    ctx: &ToolContext,
    message: &str,
    paths: &[String],
) -> Result<ToolOutcome, ToolError> {
    if ctx.read_only {
        return Err(ToolError::ReadOnly);
    }
    validate_commit_args(message, paths)?;
    let cwd = ctx.scope.resolve(".")?;

    let stage_targets: Vec<String> = if paths.is_empty() {
        vec![".".to_string()]
    } else {
        for p in paths {
            let _ = ctx.scope.resolve(p)?;
        }
        paths.to_vec()
    };

    if let Some(guard) = &ctx.guard {
        let preview = format!(
            "Stage: {}\nMessage: {}",
            stage_targets.join(", "),
            message.trim()
        );
        guard
            .request_approval(
                "git_commit",
                &ctx.route_label,
                &stage_targets.join(", "),
                &preview,
                &format!("Commit {} path(s): {}", stage_targets.len(), message.trim()),
            )
            .await
            .map_err(ToolError::Denied)?;
    }

    let mut add_args = vec!["add".to_string(), "--".to_string()];
    add_args.extend(stage_targets.iter().cloned());
    let add_out = run_git(&cwd, &add_args, ctx.sensitive_mode).await?;
    if add_out.exit_code != 0 {
        return Err(ToolError::Internal(format!(
            "git add failed (exit {}): {}",
            add_out.exit_code,
            add_out.stderr.trim()
        )));
    }

    let commit_args = vec!["commit".to_string(), "-m".to_string(), message.to_string()];
    let commit_out = run_git(&cwd, &commit_args, ctx.sensitive_mode).await?;
    if commit_out.exit_code != 0 {
        return Err(ToolError::Internal(format!(
            "git commit failed (exit {}): {}{}",
            commit_out.exit_code,
            commit_out.stdout.trim(),
            commit_out.stderr.trim()
        )));
    }

    Ok(ToolOutcome {
        text: commit_out.stdout.trim_end().to_string(),
        path: Some(stage_targets.join(", ")),
        snapshot_id: None,
        diff: None,
        cache_hit: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;
    use wire_core::AccessScope;

    fn ctx_for(root: &Path, read_only: bool) -> ToolContext {
        ToolContext::basic(
            AccessScope::Jailed {
                slug: "repo".to_string(),
                root: root.to_path_buf(),
            },
            SensitiveMode::Strict,
            read_only,
        )
    }

    async fn init_temp_repo(root: &Path) {
        for args in [
            vec!["init".to_string()],
            vec![
                "config".to_string(),
                "user.email".to_string(),
                "test@wire.local".to_string(),
            ],
            vec![
                "config".to_string(),
                "user.name".to_string(),
                "wire-test".to_string(),
            ],
        ] {
            let res = run_git(root, &args, SensitiveMode::Off).await.unwrap();
            assert_eq!(res.exit_code, 0, "git {:?} failed: {}", args, res.stderr);
        }
    }

    #[test]
    fn commit_validation_blocks_amend_force_and_flag_paths() {
        assert!(validate_commit_args("feat: add metrics", &["src/lib.rs".into()]).is_ok());
        assert!(matches!(
            validate_commit_args("--amend fix typo", &[]),
            Err(ToolError::Denied(_))
        ));
        assert!(matches!(
            validate_commit_args("--force push", &[]),
            Err(ToolError::Denied(_))
        ));
        assert!(matches!(
            validate_commit_args("ok", &["--force".into()]),
            Err(ToolError::Denied(_))
        ));
        assert!(matches!(
            validate_commit_args("ok", &["--amend".into()]),
            Err(ToolError::Denied(_))
        ));
        assert!(matches!(
            validate_commit_args("ok", &["-f".into()]),
            Err(ToolError::Denied(_))
        ));
    }

    #[tokio::test]
    async fn git_status_and_diff_respect_readonly_and_report_changes() {
        let dir = tempdir().unwrap();
        init_temp_repo(dir.path()).await;

        fs::write(dir.path().join("hello.txt"), "one\n").unwrap();
        let rw = ctx_for(dir.path(), false);
        let ro = ctx_for(dir.path(), true);

        // Read-only routes must block mutating git tools.
        assert!(matches!(
            git_commit(&ro, "init", &[]).await,
            Err(ToolError::ReadOnly)
        ));
        assert!(matches!(
            git_branch(&ro, Some("feat"), true).await,
            Err(ToolError::ReadOnly)
        ));

        let committed = git_commit(&rw, "initial", &["hello.txt".into()])
            .await
            .unwrap();
        assert!(committed.text.contains("initial"));

        fs::write(dir.path().join("hello.txt"), "one\ntwo\n").unwrap();
        let st = git_status(&ro).await.unwrap();
        assert!(st.text.contains("hello.txt"));

        let diff = git_diff(&ro, false, Some("hello.txt")).await.unwrap();
        assert!(diff.text.contains("+two"));
        assert!(diff.diff.is_some());
    }
}
