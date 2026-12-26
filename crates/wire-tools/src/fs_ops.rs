use crate::diff::unified_diff;
use crate::{ToolContext, ToolError, ToolOutcome};
use ignore::WalkBuilder;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::AsyncWriteExt;
use wire_core::{
    check_path_access, is_sensitive_path, redact_secrets, relative_display, truncate_utf8,
    DeltaResult,
};

pub const MAX_READ_BYTES: usize = 256 * 1024;
const BINARY_PROBE_BYTES: usize = 8 * 1024;
const DEFAULT_LIST_MAX: usize = 200;
const HARD_LIST_MAX: usize = 2000;

static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub fn is_likely_binary(bytes: &[u8]) -> bool {
    let probe = &bytes[..bytes.len().min(BINARY_PROBE_BYTES)];
    probe.contains(&0)
}

fn check_sensitive(resolved: &Path, display: &str, ctx: &ToolContext) -> Result<(), ToolError> {
    check_path_access(display, ctx.sensitive_mode)?;
    check_path_access(&resolved.to_string_lossy(), ctx.sensitive_mode)?;
    Ok(())
}

pub async fn read_file(
    ctx: &ToolContext,
    path: &str,
    start_line: Option<usize>,
    end_line: Option<usize>,
) -> Result<String, ToolError> {
    let (text, _hit) = read_file_with_delta(ctx, path, start_line, end_line, None, false).await?;
    Ok(text)
}

pub async fn read_file_with_delta(
    ctx: &ToolContext,
    path: &str,
    start_line: Option<usize>,
    end_line: Option<usize>,
    session_id: Option<&str>,
    delta_only: bool,
) -> Result<(String, bool), ToolError> {
    let resolved = ctx.scope.resolve(path)?;
    let rel = relative_display(ctx.scope.base_dir(), &resolved);
    check_sensitive(&resolved, &rel, ctx)?;

    let meta = tokio::fs::metadata(&resolved).await?;
    if !meta.is_file() {
        return Err(ToolError::InvalidInput(format!(
            "path is not a regular file: {rel}"
        )));
    }

    let bytes = tokio::fs::read(&resolved).await?;
    if is_likely_binary(&bytes) {
        return Err(ToolError::InvalidInput(format!(
            "refusing to read binary file ({} bytes): {rel}",
            bytes.len()
        )));
    }

    let raw = String::from_utf8(bytes)
        .map_err(|_| ToolError::InvalidInput(format!("file is not valid UTF-8: {rel}")))?;

    let (slice_text, header) = if start_line.is_some() || end_line.is_some() {
        let lines: Vec<&str> = raw.lines().collect();
        let total = lines.len();
        let start = start_line.unwrap_or(1).max(1);
        let end = end_line.unwrap_or(total).min(total);

        if total == 0 || start > total {
            (
                String::new(),
                format!("# {rel} (0 lines in range, {total} total)"),
            )
        } else if start > end {
            return Err(ToolError::InvalidInput(format!(
                "start_line ({start}) must be <= end_line ({end})"
            )));
        } else {
            let mut body = String::new();
            for (offset, line) in lines[(start - 1)..end].iter().enumerate() {
                body.push_str(&(start + offset).to_string());
                body.push_str(": ");
                body.push_str(line);
                body.push('\n');
            }
            (body, format!("# {rel} (lines {start}-{end} of {total})"))
        }
    } else {
        let total_lines = raw.lines().count();
        (raw, format!("# {rel} ({total_lines} lines)"))
    };

    let redacted = redact_secrets(&slice_text, ctx.sensitive_mode);
    let mut cache_hit = false;
    let body = if delta_only && start_line.is_none() && end_line.is_none() {
        if let (Some(delta), Some(sess)) = (&ctx.delta, session_id.filter(|s| !s.is_empty())) {
            match delta.record_or_diff(sess, &resolved, &redacted) {
                DeltaResult::Unchanged { hash_hex, .. } => {
                    cache_hit = true;
                    return Ok((
                        format!("# {rel} [UNCHANGED blake3:{}]", &hash_hex[..12.min(hash_hex.len())]),
                        true,
                    ));
                }
                DeltaResult::Diff {
                    unified_diff,
                    saved_bytes,
                    ..
                } => {
                    cache_hit = true;
                    return Ok((
                        format!("# {rel} [DELTA saved {saved_bytes} bytes]\n{unified_diff}"),
                        true,
                    ));
                }
                DeltaResult::Full { .. } => redacted,
            }
        } else {
            redacted
        }
    } else {
        if start_line.is_none() && end_line.is_none() {
            if let (Some(delta), Some(sess)) = (&ctx.delta, session_id.filter(|s| !s.is_empty())) {
                let _ = delta.record_or_diff(sess, &resolved, &redacted);
            }
        }
        redacted
    };

    if body.len() > MAX_READ_BYTES {
        let clipped = truncate_utf8(&body, MAX_READ_BYTES);
        Ok((
            format!(
                "{header}\n{clipped}\n\n[truncated: showing {} of {} bytes; use start_line/end_line to read more]",
                clipped.len(),
                body.len()
            ),
            cache_hit,
        ))
    } else {
        Ok((format!("{header}\n{body}"), cache_hit))
    }
}

pub async fn write_file(ctx: &ToolContext, path: &str, content: &str) -> Result<String, ToolError> {
    Ok(write_file_detailed(ctx, path, content).await?.text)
}

pub async fn write_file_detailed(
    ctx: &ToolContext,
    path: &str,
    content: &str,
) -> Result<ToolOutcome, ToolError> {
    if ctx.read_only {
        return Err(ToolError::ReadOnly);
    }

    let resolved = ctx.scope.resolve(path)?;
    let rel = relative_display(ctx.scope.base_dir(), &resolved);
    check_sensitive(&resolved, &rel, ctx)?;

    let existing = match tokio::fs::read(&resolved).await {
        Ok(bytes) => {
            if is_likely_binary(&bytes) {
                None
            } else {
                String::from_utf8(bytes).ok()
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(ToolError::Io(e)),
    };

    let diff_raw = match &existing {
        Some(prev) => unified_diff(&rel, prev, content),
        None => unified_diff(&rel, "", content),
    };
    let safe_diff = redact_secrets(&diff_raw, ctx.sensitive_mode);
    let summary = if existing.is_some() {
        format!("Overwrite {rel} ({} bytes)", content.len())
    } else {
        format!("Create {rel} ({} bytes)", content.len())
    };

    if let Some(guard) = &ctx.guard {
        guard
            .request_approval("write_file", &ctx.route_label, &rel, &safe_diff, &summary)
            .await
            .map_err(ToolError::Denied)?;
    }

    let snapshot_id = if let Some(undo) = &ctx.undo {
        let snap = undo
            .record_snapshot(
                &ctx.route_label,
                &resolved,
                &rel,
                "write_file",
                existing.as_deref(),
                &safe_diff,
            )
            .map_err(|e| ToolError::Internal(format!("undo snapshot failed: {e}")))?;
        Some(snap.id)
    } else {
        None
    };

    atomic_write(&resolved, content.as_bytes()).await?;
    if let Some(delta) = &ctx.delta {
        delta.invalidate_path(&resolved);
    }
    if let Some(index) = &ctx.index {
        if let Some(slug) = ctx.scope.slug() {
            index.reindex_file(slug, &resolved);
        }
    }
    let lines = content.lines().count();
    Ok(ToolOutcome {
        text: format!("wrote {} bytes ({lines} lines) to {rel}", content.len()),
        path: Some(rel),
        snapshot_id,
        diff: if safe_diff.is_empty() {
            None
        } else {
            Some(safe_diff)
        },
        cache_hit: false,
    })
}

pub async fn edit_file(
    ctx: &ToolContext,
    path: &str,
    old_str: &str,
    new_str: &str,
    replace_all: bool,
) -> Result<String, ToolError> {
    Ok(edit_file_detailed(ctx, path, old_str, new_str, replace_all)
        .await?
        .text)
}

pub async fn edit_file_detailed(
    ctx: &ToolContext,
    path: &str,
    old_str: &str,
    new_str: &str,
    replace_all: bool,
) -> Result<ToolOutcome, ToolError> {
    if ctx.read_only {
        return Err(ToolError::ReadOnly);
    }
    if old_str.is_empty() {
        return Err(ToolError::InvalidInput(
            "old_str must not be empty".to_string(),
        ));
    }

    let resolved = ctx.scope.resolve(path)?;
    let rel = relative_display(ctx.scope.base_dir(), &resolved);
    check_sensitive(&resolved, &rel, ctx)?;

    let bytes = tokio::fs::read(&resolved).await?;
    if is_likely_binary(&bytes) {
        return Err(ToolError::InvalidInput(format!(
            "refusing to edit binary file: {rel}"
        )));
    }
    let original = String::from_utf8(bytes)
        .map_err(|_| ToolError::InvalidInput(format!("file is not valid UTF-8: {rel}")))?;

    let matches = original.matches(old_str).count();
    if matches == 0 {
        return Err(ToolError::InvalidInput(format!(
            "old_str not found in {rel}"
        )));
    }
    if matches > 1 && !replace_all {
        return Err(ToolError::InvalidInput(format!(
            "old_str matched {matches} locations in {rel}; provide more context or set replace_all: true"
        )));
    }

    let updated = if replace_all {
        original.replace(old_str, new_str)
    } else {
        original.replacen(old_str, new_str, 1)
    };

    if updated == original {
        return Ok(ToolOutcome {
            text: format!("no changes made to {rel}"),
            path: Some(rel),
            snapshot_id: None,
            diff: None,
            cache_hit: false,
        });
    }

    let diff = unified_diff(&rel, &original, &updated);
    let safe_diff = redact_secrets(&diff, ctx.sensitive_mode);
    let summary = format!("Edit {rel} ({matches} replacement(s))");

    if let Some(guard) = &ctx.guard {
        guard
            .request_approval("edit_file", &ctx.route_label, &rel, &safe_diff, &summary)
            .await
            .map_err(ToolError::Denied)?;
    }

    let snapshot_id = if let Some(undo) = &ctx.undo {
        let snap = undo
            .record_snapshot(
                &ctx.route_label,
                &resolved,
                &rel,
                "edit_file",
                Some(&original),
                &safe_diff,
            )
            .map_err(|e| ToolError::Internal(format!("undo snapshot failed: {e}")))?;
        Some(snap.id)
    } else {
        None
    };

    atomic_write(&resolved, updated.as_bytes()).await?;
    if let Some(delta) = &ctx.delta {
        delta.invalidate_path(&resolved);
    }
    if let Some(index) = &ctx.index {
        if let Some(slug) = ctx.scope.slug() {
            index.reindex_file(slug, &resolved);
        }
    }
    Ok(ToolOutcome {
        text: format!("edited {rel} ({matches} replacement(s))\n{safe_diff}"),
        path: Some(rel),
        snapshot_id,
        diff: Some(safe_diff),
        cache_hit: false,
    })
}

pub async fn list_dir(
    ctx: &ToolContext,
    path: &str,
    max_entries: Option<usize>,
    show_hidden: bool,
) -> Result<String, ToolError> {
    let resolved = ctx.scope.resolve(path)?;
    let rel = relative_display(ctx.scope.base_dir(), &resolved);

    let meta = tokio::fs::metadata(&resolved).await?;
    if !meta.is_dir() {
        return Err(ToolError::InvalidInput(format!(
            "path is not a directory: {rel}"
        )));
    }

    let limit = max_entries
        .unwrap_or(DEFAULT_LIST_MAX)
        .clamp(1, HARD_LIST_MAX);
    let mode = ctx.sensitive_mode;
    let base_dir = ctx.scope.base_dir().to_path_buf();
    let dir_clone = resolved.clone();

    let (entries, truncated) = tokio::task::spawn_blocking(move || -> Result<_, ToolError> {
        let mut builder = WalkBuilder::new(&dir_clone);
        builder
            .max_depth(Some(1))
            .hidden(!show_hidden)
            .git_ignore(true)
            .git_global(true)
            .git_exclude(true)
            .ignore(true)
            .parents(true)
            .follow_links(false)
            .sort_by_file_name(std::cmp::Ord::cmp);

        let mut dirs_out: Vec<String> = Vec::new();
        let mut files_out: Vec<String> = Vec::new();
        let mut hit_limit = false;

        for result in builder.build() {
            let entry = match result {
                Ok(e) => e,
                Err(_) => continue,
            };
            if entry.depth() == 0 {
                continue;
            }
            if dirs_out.len() + files_out.len() >= limit {
                hit_limit = true;
                break;
            }

            let entry_path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let entry_rel = relative_display(&base_dir, entry_path);
            let protected = is_sensitive_path(&entry_rel, mode)
                || is_sensitive_path(&entry_path.to_string_lossy(), mode);
            let is_dir = entry.file_type().is_some_and(|ft| ft.is_dir());

            if is_dir {
                if protected {
                    dirs_out.push(format!("{name}/ [protected]"));
                } else {
                    dirs_out.push(format!("{name}/"));
                }
            } else if protected {
                files_out.push(format!("{name} [protected]"));
            } else {
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                files_out.push(format!("{name} ({})", format_bytes(size)));
            }
        }

        dirs_out.extend(files_out);
        Ok((dirs_out, hit_limit))
    })
    .await
    .map_err(|e| ToolError::Internal(format!("list_dir task failed: {e}")))??;

    if entries.is_empty() {
        return Ok(format!("# {rel}/ (empty)"));
    }

    let mut out = format!("# {rel}/ ({} entries)\n", entries.len());
    out.push_str(&entries.join("\n"));
    if truncated {
        out.push_str(&format!("\n... [truncated at {limit} entries]"));
    }
    Ok(out)
}

pub async fn atomic_write(target: &Path, bytes: &[u8]) -> Result<(), ToolError> {
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent).await?;
        }
    }

    let parent: PathBuf = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".wire-tmp-{}-{seq}", std::process::id()));

    let write_res = async {
        let mut file = tokio::fs::File::create(&tmp_path).await?;
        file.write_all(bytes).await?;
        file.sync_all().await?;
        file.shutdown().await?;
        Ok::<(), std::io::Error>(())
    }
    .await;

    if let Err(err) = write_res {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(ToolError::Io(err));
    }

    if let Err(err) = tokio::fs::rename(&tmp_path, target).await {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(ToolError::Io(err));
    }

    Ok(())
}

fn format_bytes(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * 1024;
    if bytes >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    } else if bytes >= KIB {
        format!("{:.1} KiB", bytes as f64 / KIB as f64)
    } else {
        format!("{bytes} B")
    }
}
