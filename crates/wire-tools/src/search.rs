use crate::fs_ops::is_likely_binary;
use crate::{ToolContext, ToolError};
use globset::{Glob, GlobMatcher};
use ignore::{WalkBuilder, WalkState};
use regex::RegexBuilder;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use wire_core::{is_sensitive_path, redact_secrets, relative_display, truncate_utf8};

const DEFAULT_SEARCH_MAX: usize = 100;
const HARD_SEARCH_MAX: usize = 500;
const MAX_SEARCH_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_MATCH_LINE_BYTES: usize = 240;

const DEFAULT_GLOB_MAX: usize = 200;
const HARD_GLOB_MAX: usize = 2000;

pub struct SearchParams<'a> {
    pub query: &'a str,
    pub path: &'a str,
    pub case_sensitive: bool,
    pub use_regex: bool,
    pub max_results: Option<usize>,
    pub glob: Option<&'a str>,
}

fn compile_glob(pattern: &str) -> Result<(GlobMatcher, bool), ToolError> {
    let has_slash = pattern.contains('/') || pattern.contains('\\');
    let matcher = Glob::new(pattern)
        .map_err(|e| ToolError::InvalidInput(format!("invalid glob pattern '{pattern}': {e}")))?
        .compile_matcher();
    Ok((matcher, has_slash))
}

fn glob_matches(matcher: &GlobMatcher, has_slash: bool, rel: &str, name: &str) -> bool {
    if matcher.is_match(rel) {
        return true;
    }
    !has_slash && matcher.is_match(name)
}

pub async fn search_files(
    ctx: &ToolContext,
    params: SearchParams<'_>,
) -> Result<String, ToolError> {
    if params.query.is_empty() {
        return Err(ToolError::InvalidInput(
            "query must not be empty".to_string(),
        ));
    }

    let resolved = ctx.scope.resolve(params.path)?;
    let pattern = if params.use_regex {
        params.query.to_string()
    } else {
        regex::escape(params.query)
    };
    let regex = Arc::new(
        RegexBuilder::new(&pattern)
            .case_insensitive(!params.case_sensitive)
            .build()
            .map_err(|e| ToolError::InvalidInput(format!("invalid search pattern: {e}")))?,
    );

    let glob_filter = match params.glob {
        Some(g) if !g.trim().is_empty() => Some(Arc::new(compile_glob(g.trim())?)),
        _ => None,
    };

    let max_results = params
        .max_results
        .unwrap_or(DEFAULT_SEARCH_MAX)
        .clamp(1, HARD_SEARCH_MAX);
    let mode = ctx.sensitive_mode;
    let base_dir: PathBuf = ctx.scope.base_dir().to_path_buf();
    let search_root = resolved.clone();

    if !params.use_regex && params.glob.is_none() && params.query.len() >= 3 && params.path == "." {
        if let (Some(index), Some(slug)) = (&ctx.index, ctx.scope.slug()) {
            let hits = index.search(slug, params.query, max_results);
            if !hits.is_empty() {
                let mut out = String::new();
                for h in hits {
                    if params.case_sensitive && !h.text.contains(params.query) {
                        continue;
                    }
                    if is_sensitive_path(&h.path, mode) {
                        continue;
                    }
                    let redacted = redact_secrets(h.text.trim(), mode);
                    let clipped = if redacted.len() > MAX_MATCH_LINE_BYTES {
                        format!("{}...", truncate_utf8(&redacted, MAX_MATCH_LINE_BYTES))
                    } else {
                        redacted
                    };
                    out.push_str(&format!("{}:{}: {clipped}\n", h.path, h.line));
                }
                if !out.is_empty() {
                    return Ok(out.trim_end().to_string());
                }
            }
        }
    }

    let (mut matches, truncated) = tokio::task::spawn_blocking(move || {
        let mut builder = WalkBuilder::new(&search_root);
        builder
            .hidden(false)
            .git_ignore(true)
            .git_global(true)
            .git_exclude(true)
            .ignore(true)
            .parents(true)
            .follow_links(false)
            .filter_entry(|entry| entry.file_name() != ".git");

        let count = Arc::new(AtomicUsize::new(0));
        let truncated = Arc::new(AtomicBool::new(false));
        let results: Arc<Mutex<Vec<(String, usize, String)>>> = Arc::new(Mutex::new(Vec::new()));

        builder.build_parallel().run(|| {
            let regex = Arc::clone(&regex);
            let glob_filter = glob_filter.clone();
            let count = Arc::clone(&count);
            let truncated = Arc::clone(&truncated);
            let results = Arc::clone(&results);
            let base_dir = base_dir.clone();

            Box::new(move |entry_res| {
                if count.load(Ordering::Relaxed) >= max_results {
                    return WalkState::Quit;
                }
                let Ok(entry) = entry_res else {
                    return WalkState::Continue;
                };
                if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                    return WalkState::Continue;
                }

                let path = entry.path();
                let rel = relative_display(&base_dir, path);
                if is_sensitive_path(&rel, mode) || is_sensitive_path(&path.to_string_lossy(), mode)
                {
                    return WalkState::Continue;
                }

                if let Some((matcher, has_slash)) = glob_filter.as_deref() {
                    let name = entry.file_name().to_string_lossy();
                    if !glob_matches(matcher, *has_slash, &rel, &name) {
                        return WalkState::Continue;
                    }
                }

                let Ok(meta) = entry.metadata() else {
                    return WalkState::Continue;
                };
                if meta.len() > MAX_SEARCH_FILE_BYTES {
                    return WalkState::Continue;
                }

                let Ok(bytes) = fs::read(path) else {
                    return WalkState::Continue;
                };
                if is_likely_binary(&bytes) {
                    return WalkState::Continue;
                }
                let Ok(text) = String::from_utf8(bytes) else {
                    return WalkState::Continue;
                };

                let mut local_hits = Vec::new();
                for (idx, line) in text.lines().enumerate() {
                    if regex.is_match(line) {
                        let prev = count.fetch_add(1, Ordering::Relaxed);
                        if prev >= max_results {
                            truncated.store(true, Ordering::Relaxed);
                            if !local_hits.is_empty() {
                                if let Ok(mut guard) = results.lock() {
                                    guard.extend(local_hits);
                                }
                            }
                            return WalkState::Quit;
                        }
                        let redacted = redact_secrets(line.trim(), mode);
                        let clipped = if redacted.len() > MAX_MATCH_LINE_BYTES {
                            format!("{}...", truncate_utf8(&redacted, MAX_MATCH_LINE_BYTES))
                        } else {
                            redacted
                        };
                        local_hits.push((rel.clone(), idx + 1, clipped));
                    }
                }

                if !local_hits.is_empty() {
                    if let Ok(mut guard) = results.lock() {
                        guard.extend(local_hits);
                    }
                }

                WalkState::Continue
            })
        });

        let collected = match results.lock() {
            Ok(mut guard) => std::mem::take(&mut *guard),
            Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
        };
        (collected, truncated.load(Ordering::Relaxed))
    })
    .await
    .map_err(|e| ToolError::Internal(format!("search_files task failed: {e}")))?;

    if matches.is_empty() {
        return Ok("no matches found".to_string());
    }

    matches.sort_by_key(|a| (a.0.clone(), a.1));
    let mut out = String::new();
    for (rel, line_no, text) in &matches {
        out.push_str(&format!("{rel}:{line_no}: {text}\n"));
    }
    if truncated {
        out.push_str(&format!("... [truncated at {max_results} matches]\n"));
    }
    Ok(out.trim_end().to_string())
}

pub async fn glob_files(
    ctx: &ToolContext,
    pattern: &str,
    path: &str,
    max_results: Option<usize>,
) -> Result<String, ToolError> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return Err(ToolError::InvalidInput(
            "pattern must not be empty".to_string(),
        ));
    }

    let resolved = ctx.scope.resolve(path)?;
    let (matcher, has_slash) = compile_glob(trimmed)?;
    let limit = max_results
        .unwrap_or(DEFAULT_GLOB_MAX)
        .clamp(1, HARD_GLOB_MAX);
    let mode = ctx.sensitive_mode;
    let base_dir = ctx.scope.base_dir().to_path_buf();
    let search_root = resolved.clone();

    let (mut matched, truncated) = tokio::task::spawn_blocking(move || {
        let mut builder = WalkBuilder::new(&search_root);
        builder
            .hidden(false)
            .git_ignore(true)
            .git_global(true)
            .git_exclude(true)
            .ignore(true)
            .parents(true)
            .follow_links(false)
            .filter_entry(|entry| entry.file_name() != ".git");

        let mut out: Vec<String> = Vec::new();
        let mut hit_limit = false;

        for result in builder.build() {
            let Ok(entry) = result else {
                continue;
            };
            if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                continue;
            }
            let entry_path = entry.path();
            let rel = relative_display(&base_dir, entry_path);
            if is_sensitive_path(&rel, mode)
                || is_sensitive_path(&entry_path.to_string_lossy(), mode)
            {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if glob_matches(&matcher, has_slash, &rel, &name) {
                if out.len() >= limit {
                    hit_limit = true;
                    break;
                }
                out.push(rel);
            }
        }

        (out, hit_limit)
    })
    .await
    .map_err(|e| ToolError::Internal(format!("glob_files task failed: {e}")))?;

    if matched.is_empty() {
        return Ok(format!("no files matching '{trimmed}'"));
    }

    matched.sort();
    let mut out = matched.join("\n");
    if truncated {
        out.push_str(&format!("\n... [truncated at {limit} files]"));
    }
    Ok(out)
}
