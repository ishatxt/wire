use crate::context_caps::sniff_binary;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use wire_core::{
    check_path_access, redact_secrets, relative_display, truncate_utf8, AccessScope, DeltaCache,
    GuardController, SensitiveMode, UndoStore,
};
use wire_index::IndexManager;
use wire_tools::unified_diff;

pub const DEFAULT_SIMILARITY_THRESHOLD: f32 = 0.85;
const MAX_LCS_CHARS: usize = 16_384;
const MAX_INLINE_DIFF_CHARS: usize = 1_200;
const MAX_CANDIDATES: usize = 5;

static BATCH_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MatchTier {
    Exact,
    Whitespace,
    Fuzzy,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EditHunk {
    pub path: String,
    pub old_text: String,
    pub new_text: String,
    #[serde(default)]
    pub expected_replacements: Option<usize>,
    #[serde(default)]
    pub similarity_threshold: Option<f32>,
    #[serde(default)]
    pub replace_all: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MatchCandidate {
    pub start_line: usize,
    pub end_line: usize,
    pub similarity: f64,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct HunkResult {
    pub start_line: usize,
    pub end_line: usize,
    pub match_tier: MatchTier,
    pub similarity: f64,
    pub inline_diff: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileEditSummary {
    pub path: String,
    pub hunks_applied: usize,
    pub avg_similarity: f64,
    pub hunks: Vec<HunkResult>,
    pub unified_diff: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BatchEditReport {
    pub dry_run: bool,
    pub files_modified: usize,
    pub total_hunks: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch_undo_id: Option<String>,
    pub undo_ids: Vec<String>,
    pub files: Vec<FileEditSummary>,
}

#[derive(Debug, Clone)]
pub enum EditError {
    InvalidInput(String),
    MatchMismatch {
        path: String,
        expected: usize,
        actual: usize,
        tier: Option<MatchTier>,
        threshold: f64,
        candidates: Vec<MatchCandidate>,
    },
    Binary(String),
    Denied(String),
    Blocked(String),
    Io(String),
}

impl EditError {
    pub fn audit_status(&self) -> &'static str {
        match self {
            EditError::Denied(_) => "denied",
            EditError::Blocked(_) => "blocked",
            EditError::Binary(_) | EditError::InvalidInput(_) | EditError::MatchMismatch { .. } | EditError::Io(_) => "error",
        }
    }

    pub fn to_structured_message(&self) -> String {
        match self {
            EditError::InvalidInput(m)
            | EditError::Binary(m)
            | EditError::Denied(m)
            | EditError::Blocked(m)
            | EditError::Io(m) => m.clone(),
            EditError::MatchMismatch {
                path,
                expected,
                actual,
                tier,
                threshold,
                candidates,
            } => {
                let tier_label = tier
                    .map(|t| match t {
                        MatchTier::Exact => "exact",
                        MatchTier::Whitespace => "whitespace",
                        MatchTier::Fuzzy => "fuzzy",
                    })
                    .unwrap_or("none");
                let payload = serde_json::json!({
                    "error": format!(
                        "Edit aborted for '{path}': expected {expected} replacement(s), found {actual} (tier={tier_label}, threshold={threshold:.2}). No files were modified."
                    ),
                    "path": path,
                    "expected_replacements": expected,
                    "actual_matches": actual,
                    "match_tier": tier_label,
                    "similarity_threshold": threshold,
                    "candidates": candidates,
                });
                serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string())
            }
        }
    }
}

struct MatchSpan {
    /// Byte start in the LF-normalized document.
    start_byte: usize,
    /// Byte end (exclusive) in the LF-normalized document.
    end_byte: usize,
    /// 1-based starting line number.
    start_line: usize,
    /// 1-based inclusive ending line number.
    end_line: usize,
    /// Exact text matched in the LF-normalized document.
    matched_text: String,
    /// Replacement text after indentation adaptation.
    replacement_text: String,
    similarity: f64,
}

fn detect_crlf(raw: &str) -> bool {
    let crlf_count = raw.matches("\r\n").count();
    if crlf_count == 0 {
        return false;
    }
    let lf_only = raw.matches('\n').count().saturating_sub(crlf_count);
    crlf_count >= lf_only
}

fn normalize_lf(raw: &str) -> String {
    if raw.contains('\r') {
        raw.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        raw.to_string()
    }
}

fn restore_line_endings(lf_text: &str, use_crlf: bool) -> String {
    if use_crlf {
        lf_text.replace('\n', "\r\n")
    } else {
        lf_text.to_string()
    }
}

fn line_number_at_byte(text: &str, byte_idx: usize) -> usize {
    let end = byte_idx.min(text.len());
    text.as_bytes()[..end]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}

/// Split text into `(start_byte, end_byte_without_newline, line_str)` entries.
fn split_line_spans(text: &str) -> Vec<(usize, usize, &str)> {
    let mut spans = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            spans.push((start, i, &text[start..i]));
            start = i + 1;
        }
        i += 1;
    }
    if start < bytes.len() {
        spans.push((start, bytes.len(), &text[start..bytes.len()]));
    }
    spans
}

fn leading_ws(line: &str) -> &str {
    let end = line
        .char_indices()
        .find(|&(_, ch)| ch != ' ' && ch != '\t')
        .map(|(idx, _)| idx)
        .unwrap_or(line.len());
    &line[..end]
}

fn common_indent_len(lines: &[&str]) -> usize {
    lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| leading_ws(l).len())
        .min()
        .unwrap_or(0)
}

fn first_non_empty_indent<'a>(lines: &[&'a str]) -> &'a str {
    lines
        .iter()
        .find(|l| !l.trim().is_empty())
        .map(|l| leading_ws(l))
        .unwrap_or("")
}

/// Adapt `new_text` indentation to match the indentation of the matched file lines.
fn reindent_replacement(old_lines: &[&str], target_lines: &[&str], new_text: &str) -> String {
    if new_text.is_empty() {
        return String::new();
    }
    let old_base = common_indent_len(old_lines);
    let target_indent = first_non_empty_indent(target_lines);
    let old_first_indent = first_non_empty_indent(old_lines);

    // Strip the target indent delta if both have uniform leading whitespace.
    let target_base = common_indent_len(target_lines);
    let target_prefix = if target_base <= target_indent.len() {
        &target_indent[..target_base]
    } else {
        target_indent
    };

    if old_base == target_base && old_first_indent == target_indent {
        return new_text.to_string();
    }

    let trailing_nl = new_text.ends_with('\n');
    let body = if trailing_nl {
        &new_text[..new_text.len() - 1]
    } else {
        new_text
    };

    let mut out_lines = Vec::new();
    for line in body.split('\n') {
        if line.trim().is_empty() {
            out_lines.push(String::new());
            continue;
        }
        let line_ws = leading_ws(line);
        let strip = old_base.min(line_ws.len());
        let remainder = &line[strip..];
        out_lines.push(format!("{target_prefix}{remainder}"));
    }

    let mut joined = out_lines.join("\n");
    if trailing_nl {
        joined.push('\n');
    }
    joined
}

fn find_exact_matches(doc: &str, old_text: &str, new_text: &str) -> Vec<MatchSpan> {
    let mut matches = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = doc[cursor..].find(old_text) {
        let start_byte = cursor + rel;
        let end_byte = start_byte + old_text.len();
        let start_line = line_number_at_byte(doc, start_byte);
        let end_trimmed = if old_text.ends_with('\n') && end_byte > start_byte {
            end_byte - 1
        } else {
            end_byte
        };
        let end_line = line_number_at_byte(doc, end_trimmed).max(start_line);
        matches.push(MatchSpan {
            start_byte,
            end_byte,
            start_line,
            end_line,
            matched_text: old_text.to_string(),
            replacement_text: new_text.to_string(),
            similarity: 1.0,
        });
        cursor = end_byte;
    }
    matches
}

fn find_whitespace_matches(doc: &str, old_text: &str, new_text: &str) -> Vec<MatchSpan> {
    let old_has_trailing_nl = old_text.ends_with('\n');
    let old_body = old_has_trailing_nl
        .then(|| &old_text[..old_text.len() - 1])
        .unwrap_or(old_text);
    let old_lines: Vec<&str> = old_body.split('\n').collect();
    if old_lines.is_empty() {
        return Vec::new();
    }
    let trimmed_old: Vec<&str> = old_lines.iter().map(|l| l.trim()).collect();

    let doc_spans = split_line_spans(doc);
    let m = trimmed_old.len();
    if doc_spans.len() < m {
        return Vec::new();
    }

    let mut matches = Vec::new();
    let mut idx = 0usize;
    while idx + m <= doc_spans.len() {
        let mut ok = true;
        for j in 0..m {
            if doc_spans[idx + j].2.trim() != trimmed_old[j] {
                ok = false;
                break;
            }
        }
        if ok {
            let start_byte = doc_spans[idx].0;
            let mut end_byte = doc_spans[idx + m - 1].1;
            if old_has_trailing_nl && end_byte < doc.len() && doc.as_bytes()[end_byte] == b'\n' {
                end_byte += 1;
            }
            let target_lines: Vec<&str> = doc_spans[idx..idx + m].iter().map(|s| s.2).collect();
            let mut replacement_text = reindent_replacement(&old_lines, &target_lines, new_text);
            // Keep trailing newline alignment consistent with matched slice.
            if old_has_trailing_nl
                && !replacement_text.is_empty()
                && !replacement_text.ends_with('\n')
                && doc[start_byte..end_byte].ends_with('\n')
            {
                replacement_text.push('\n');
            }
            matches.push(MatchSpan {
                start_byte,
                end_byte,
                start_line: idx + 1,
                end_line: idx + m,
                matched_text: doc[start_byte..end_byte].to_string(),
                replacement_text,
                similarity: 0.99,
            });
            idx += m;
        } else {
            idx += 1;
        }
    }
    matches
}

fn normalized_for_similarity(lines: &[&str]) -> String {
    lines
        .iter()
        .map(|l| l.trim())
        .collect::<Vec<_>>()
        .join("\n")
}

fn dice_bigram_similarity(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    if ac.len() < 2 || bc.len() < 2 {
        return if ac == bc { 1.0 } else { 0.0 };
    }
    let mut a_bigrams: BTreeMap<(char, char), usize> = BTreeMap::new();
    for pair in ac.windows(2) {
        *a_bigrams.entry((pair[0], pair[1])).or_insert(0) += 1;
    }
    let mut overlap = 0usize;
    for pair in bc.windows(2) {
        if let Some(count) = a_bigrams.get_mut(&(pair[0], pair[1])) {
            if *count > 0 {
                *count -= 1;
                overlap += 1;
            }
        }
    }
    let total = (ac.len() - 1) + (bc.len() - 1);
    (2.0 * overlap as f64) / total as f64
}

fn levenshtein_ratio(a: &str, b: &str) -> Option<f64> {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let m = ac.len();
    let n = bc.len();
    let max_len = m.max(n);
    if max_len == 0 {
        return Some(1.0);
    }
    if m.saturating_mul(n) > 250_000 {
        return None;
    }

    let mut prev: Vec<usize> = (0..=n).collect();
    let mut curr = vec![0usize; n + 1];
    for i in 1..=m {
        curr[0] = i;
        for j in 1..=n {
            let cost = usize::from(ac[i - 1] != bc[j - 1]);
            curr[j] = (prev[j] + 1)
                .min(curr[j - 1] + 1)
                .min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    let dist = prev[n];
    Some(1.0 - (dist as f64 / max_len as f64))
}

fn similarity_score(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    let dice = dice_bigram_similarity(a, b);
    match levenshtein_ratio(a, b) {
        Some(lev) => 0.5 * dice + 0.5 * lev,
        None => dice,
    }
}

fn find_fuzzy_windows(
    doc: &str,
    old_text: &str,
    new_text: &str,
    threshold: f64,
    include_near_misses: bool,
) -> (Vec<MatchSpan>, Vec<MatchCandidate>) {
    let old_has_trailing_nl = old_text.ends_with('\n');
    let old_body = old_has_trailing_nl
        .then(|| &old_text[..old_text.len() - 1])
        .unwrap_or(old_text);
    let old_lines: Vec<&str> = old_body.split('\n').collect();
    let m = old_lines.len();
    let doc_spans = split_line_spans(doc);
    if m == 0 || doc_spans.len() < m {
        return (Vec::new(), Vec::new());
    }

    let query_norm = normalized_for_similarity(&old_lines);
    let mut scored: Vec<(usize, f64)> = Vec::new();
    let mut near: Vec<(usize, f64)> = Vec::new();
    let near_floor = if include_near_misses { 0.35 } else { threshold };

    for idx in 0..=(doc_spans.len() - m) {
        let window_lines: Vec<&str> = doc_spans[idx..idx + m].iter().map(|s| s.2).collect();
        let cand_norm = normalized_for_similarity(&window_lines);
        let score = similarity_score(&query_norm, &cand_norm);
        if score >= threshold {
            scored.push((idx, score));
        }
        if include_near_misses && score >= near_floor {
            near.push((idx, score));
        }
    }

    // Prefer highest-scoring non-overlapping windows for fuzzy application.
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut chosen: Vec<(usize, f64)> = Vec::new();
    for (idx, score) in scored {
        let overlaps = chosen
            .iter()
            .any(|&(other, _)| idx < other + m && other < idx + m);
        if !overlaps {
            chosen.push((idx, score));
        }
    }
    chosen.sort_by_key(|&(idx, _)| idx);

    let spans = chosen
        .into_iter()
        .map(|(idx, score)| {
            let start_byte = doc_spans[idx].0;
            let mut end_byte = doc_spans[idx + m - 1].1;
            if old_has_trailing_nl && end_byte < doc.len() && doc.as_bytes()[end_byte] == b'\n' {
                end_byte += 1;
            }
            let target_lines: Vec<&str> = doc_spans[idx..idx + m].iter().map(|s| s.2).collect();
            let mut replacement_text = reindent_replacement(&old_lines, &target_lines, new_text);
            if old_has_trailing_nl
                && !replacement_text.is_empty()
                && !replacement_text.ends_with('\n')
                && doc[start_byte..end_byte].ends_with('\n')
            {
                replacement_text.push('\n');
            }
            MatchSpan {
                start_byte,
                end_byte,
                start_line: idx + 1,
                end_line: idx + m,
                matched_text: doc[start_byte..end_byte].to_string(),
                replacement_text,
                similarity: (score * 1000.0).round() / 1000.0,
            }
        })
        .collect();

    near.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut candidates = Vec::new();
    let mut used: Vec<usize> = Vec::new();
    for (idx, score) in near {
        if used.iter().any(|&other| idx < other + m && other < idx + m) {
            continue;
        }
        used.push(idx);
        let start_byte = doc_spans[idx].0;
        let end_byte = doc_spans[idx + m - 1].1;
        let snippet_raw = &doc[start_byte..end_byte];
        let snippet = truncate_utf8(snippet_raw, 180).to_string();
        candidates.push(MatchCandidate {
            start_line: idx + 1,
            end_line: idx + m,
            similarity: (score * 1000.0).round() / 1000.0,
            snippet,
        });
        if candidates.len() >= MAX_CANDIDATES {
            break;
        }
    }

    (spans, candidates)
}

fn spans_to_candidates(spans: &[MatchSpan]) -> Vec<MatchCandidate> {
    spans
        .iter()
        .take(MAX_CANDIDATES)
        .map(|s| MatchCandidate {
            start_line: s.start_line,
            end_line: s.end_line,
            similarity: s.similarity,
            snippet: truncate_utf8(&s.matched_text, 180).to_string(),
        })
        .collect()
}

/// Produce a compact character-level inline diff using `{-old-}{+new+}` segments.
pub fn inline_char_diff(old: &str, new: &str) -> String {
    if old == new {
        return String::new();
    }

    let oc: Vec<char> = old.chars().collect();
    let nc: Vec<char> = new.chars().collect();

    let mut prefix = 0usize;
    let max_prefix = oc.len().min(nc.len());
    while prefix < max_prefix && oc[prefix] == nc[prefix] {
        prefix += 1;
    }

    let mut old_end = oc.len();
    let mut new_end = nc.len();
    while old_end > prefix && new_end > prefix && oc[old_end - 1] == nc[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }

    let mid_old = &oc[prefix..old_end];
    let mid_new = &nc[prefix..new_end];

    let mut out = String::new();
    out.extend(&oc[..prefix]);

    if mid_old.len().saturating_mul(mid_new.len()) <= MAX_LCS_CHARS {
        let m = mid_old.len();
        let n = mid_new.len();
        let stride = n + 1;
        let mut dp = vec![0u32; (m + 1) * stride];
        for i in (0..m).rev() {
            for j in (0..n).rev() {
                dp[i * stride + j] = if mid_old[i] == mid_new[j] {
                    dp[(i + 1) * stride + j + 1] + 1
                } else {
                    dp[(i + 1) * stride + j].max(dp[i * stride + j + 1])
                };
            }
        }

        let mut del_buf = String::new();
        let mut ins_buf = String::new();
        let flush = |out: &mut String, del: &mut String, ins: &mut String| {
            if !del.is_empty() {
                out.push_str("{-");
                out.push_str(del);
                out.push_str("-}");
                del.clear();
            }
            if !ins.is_empty() {
                out.push_str("{+");
                out.push_str(ins);
                out.push_str("+}");
                ins.clear();
            }
        };

        let mut i = 0usize;
        let mut j = 0usize;
        while i < m && j < n {
            if mid_old[i] == mid_new[j] {
                flush(&mut out, &mut del_buf, &mut ins_buf);
                out.push(mid_old[i]);
                i += 1;
                j += 1;
            } else if dp[(i + 1) * stride + j] >= dp[i * stride + j + 1] {
                del_buf.push(mid_old[i]);
                i += 1;
            } else {
                ins_buf.push(mid_new[j]);
                j += 1;
            }
        }
        while i < m {
            del_buf.push(mid_old[i]);
            i += 1;
        }
        while j < n {
            ins_buf.push(mid_new[j]);
            j += 1;
        }
        flush(&mut out, &mut del_buf, &mut ins_buf);
    } else {
        if !mid_old.is_empty() {
            out.push_str("{-");
            out.extend(mid_old);
            out.push_str("-}");
        }
        if !mid_new.is_empty() {
            out.push_str("{+");
            out.extend(mid_new);
            out.push_str("+}");
        }
    }

    out.extend(&oc[old_end..]);

    if out.chars().count() > MAX_INLINE_DIFF_CHARS {
        let mut clipped: String = out.chars().take(MAX_INLINE_DIFF_CHARS).collect();
        clipped.push_str("…");
        clipped
    } else {
        out
    }
}

/// Pure in-memory surgical edit preserving the file's original line endings (`\r\n` vs `\n`).
pub fn apply_hunk_in_memory(
    original: &str,
    display_path: &str,
    hunk: &EditHunk,
) -> Result<(String, Vec<HunkResult>), EditError> {
    if hunk.old_text.is_empty() {
        return Err(EditError::InvalidInput(format!(
            "old_text must not be empty for '{display_path}'"
        )));
    }

    let threshold = f64::from(
        hunk.similarity_threshold
            .unwrap_or(DEFAULT_SIMILARITY_THRESHOLD)
            .clamp(0.0, 1.0),
    );
    let expected = if hunk.replace_all.unwrap_or(false) && hunk.expected_replacements.is_none() {
        None
    } else {
        Some(hunk.expected_replacements.unwrap_or(1))
    };

    let use_crlf = detect_crlf(original);
    let doc = normalize_lf(original);
    let old_lf = normalize_lf(&hunk.old_text);
    let new_lf = normalize_lf(&hunk.new_text);

    // Tier 1: Exact match
    let exact = find_exact_matches(&doc, &old_lf, &new_lf);
    let (tier, spans) = if !exact.is_empty() {
        (Some(MatchTier::Exact), exact)
    } else {
        // Tier 2: Whitespace / indentation-normalized match
        let ws = find_whitespace_matches(&doc, &old_lf, &new_lf);
        if !ws.is_empty() {
            (Some(MatchTier::Whitespace), ws)
        } else {
            // Tier 3: Sliding-window fuzzy match
            let (fuzzy, candidates) = find_fuzzy_windows(&doc, &old_lf, &new_lf, threshold, true);
            if fuzzy.is_empty() {
                return Err(EditError::MatchMismatch {
                    path: display_path.to_string(),
                    expected: expected.unwrap_or(1),
                    actual: 0,
                    tier: None,
                    threshold,
                    candidates,
                });
            }
            (Some(MatchTier::Fuzzy), fuzzy)
        }
    };

    if let Some(exp) = expected {
        if spans.len() != exp {
            return Err(EditError::MatchMismatch {
                path: display_path.to_string(),
                expected: exp,
                actual: spans.len(),
                tier,
                threshold,
                candidates: spans_to_candidates(&spans),
            });
        }
    }

    let resolved_tier = tier.unwrap_or(MatchTier::Exact);
    let mut updated_lf = String::with_capacity(doc.len() + new_lf.len());
    let mut cursor = 0usize;
    let mut results = Vec::with_capacity(spans.len());

    for span in &spans {
        updated_lf.push_str(&doc[cursor..span.start_byte]);
        updated_lf.push_str(&span.replacement_text);
        cursor = span.end_byte;
        results.push(HunkResult {
            start_line: span.start_line,
            end_line: span.end_line,
            match_tier: resolved_tier,
            similarity: span.similarity,
            inline_diff: inline_char_diff(&span.matched_text, &span.replacement_text),
        });
    }
    updated_lf.push_str(&doc[cursor..]);

    Ok((restore_line_endings(&updated_lf, use_crlf), results))
}

struct FileWork {
    resolved: PathBuf,
    display_path: String,
    original: String,
    current: String,
    hunks: Vec<HunkResult>,
}

/// Dependencies needed to execute an atomic multi-hunk batch edit.
pub struct BatchEditEnv<'a> {
    pub scope: &'a AccessScope,
    pub sensitive_mode: SensitiveMode,
    pub read_only: bool,
    pub route_label: &'a str,
    pub undo: Option<&'a Arc<UndoStore>>,
    pub guard: Option<&'a Arc<GuardController>>,
    pub delta: Option<&'a Arc<DeltaCache>>,
    pub index: Option<&'a Arc<IndexManager>>,
}

/// All-or-nothing atomic multi-hunk edit across one or more jailed files.
pub async fn execute_batch_edit(
    env: &BatchEditEnv<'_>,
    edits: &[EditHunk],
    dry_run: bool,
    tool_name: &str,
) -> Result<BatchEditReport, EditError> {
    if env.read_only {
        return Err(EditError::Blocked(
            "route is read-only; write operations are disabled".to_string(),
        ));
    }
    if edits.is_empty() {
        return Err(EditError::InvalidInput(
            "edits array must not be empty".to_string(),
        ));
    }

    let mut work_map: BTreeMap<PathBuf, FileWork> = BTreeMap::new();

    // Phase 1: Resolve, jail-verify, binary-sniff, and apply every hunk strictly in memory.
    for hunk in edits {
        let resolved = env
            .scope
            .resolve(&hunk.path)
            .map_err(|e| EditError::Blocked(e.to_string()))?;
        let display_path = relative_display(env.scope.base_dir(), &resolved);
        check_path_access(&display_path, env.sensitive_mode)
            .map_err(|e| EditError::Blocked(e.to_string()))?;
        check_path_access(&resolved.to_string_lossy(), env.sensitive_mode)
            .map_err(|e| EditError::Blocked(e.to_string()))?;

        if !work_map.contains_key(&resolved) {
            let bytes = tokio::fs::read(&resolved)
                .await
                .map_err(|e| EditError::Io(format!("failed to read '{display_path}': {e}")))?;
            if let Some(bin) = sniff_binary(&bytes, &resolved, &display_path) {
                return Err(EditError::Binary(bin.message));
            }
            let original = String::from_utf8(bytes)
                .map_err(|_| EditError::Binary(format!("file is not valid UTF-8: {display_path}")))?;
            work_map.insert(
                resolved.clone(),
                FileWork {
                    resolved: resolved.clone(),
                    display_path: display_path.clone(),
                    current: original.clone(),
                    original,
                    hunks: Vec::new(),
                },
            );
        }

        let work = work_map
            .get_mut(&resolved)
            .ok_or_else(|| EditError::Io("internal batch state error".to_string()))?;
        let (next_content, mut applied) =
            apply_hunk_in_memory(&work.current, &work.display_path, hunk)?;
        work.current = next_content;
        work.hunks.append(&mut applied);
    }

    // Build per-file diffs and summaries.
    let mut modified_files: Vec<(PathBuf, String, String, String, String, Vec<HunkResult>)> =
        Vec::new();
    let mut combined_diff = String::new();
    let mut total_hunks = 0usize;

    for work in work_map.into_values() {
        if work.current == work.original {
            continue;
        }
        let raw_diff = unified_diff(&work.display_path, &work.original, &work.current);
        let safe_diff = redact_secrets(&raw_diff, env.sensitive_mode);
        total_hunks += work.hunks.len();
        if !combined_diff.is_empty() {
            combined_diff.push('\n');
        }
        combined_diff.push_str(&safe_diff);
        modified_files.push((
            work.resolved,
            work.display_path,
            work.original,
            work.current,
            safe_diff,
            work.hunks,
        ));
    }

    if dry_run || modified_files.is_empty() {
        let files: Vec<FileEditSummary> = modified_files
            .into_iter()
            .map(|(_, path, _, _, udiff, hunks)| {
                let count = hunks.len();
                let avg_sim = if count > 0 {
                    hunks.iter().map(|h| h.similarity).sum::<f64>() / count as f64
                } else {
                    0.0
                };
                FileEditSummary {
                    path,
                    hunks_applied: count,
                    avg_similarity: (avg_sim * 1000.0).round() / 1000.0,
                    hunks,
                    unified_diff: udiff,
                    undo_id: None,
                }
            })
            .collect();
        return Ok(BatchEditReport {
            dry_run,
            files_modified: files.len(),
            total_hunks,
            batch_undo_id: None,
            undo_ids: Vec::new(),
            files,
        });
    }

    // Phase 2: Guarded Mode approval with redacted combined diff preview.
    if let Some(guard) = env.guard {
        let summary = format!(
            "{tool_name}: {} hunk(s) across {} file(s)",
            total_hunks,
            modified_files.len()
        );
        let target_label = if modified_files.len() == 1 {
            modified_files[0].1.as_str()
        } else {
            "batch"
        };
        guard
            .request_approval(
                tool_name,
                env.route_label,
                target_label,
                &combined_diff,
                &summary,
            )
            .await
            .map_err(EditError::Denied)?;
    }

    // Phase 3: Snapshot every target file via Time-Travel Undo before mutating disk.
    let mut undo_ids: Vec<String> = Vec::new();
    let mut file_undo_ids: Vec<Option<String>> = Vec::with_capacity(modified_files.len());
    for (resolved, display_path, original, _, safe_diff, _) in &modified_files {
        let snap_id = if let Some(undo) = env.undo {
            let snap = undo
                .record_snapshot(
                    env.route_label,
                    resolved,
                    display_path,
                    tool_name,
                    Some(original.as_str()),
                    safe_diff,
                )
                .map_err(|e| EditError::Io(format!("undo snapshot failed: {e}")))?;
            undo_ids.push(snap.id.clone());
            Some(snap.id)
        } else {
            None
        };
        file_undo_ids.push(snap_id);
    }

    // Phase 4: Atomic writes with full in-memory rollback on any mid-batch write error.
    let mut written: Vec<(PathBuf, String)> = Vec::new();
    for (resolved, display_path, original, updated, _, _) in &modified_files {
        if let Err(err) = atomic_write_cross_platform(resolved, updated.as_bytes()).await {
            let mut rollback_failures = 0usize;
            for (prev_path, prev_content) in written.iter().rev() {
                if atomic_write_cross_platform(prev_path, prev_content.as_bytes())
                    .await
                    .is_err()
                {
                    rollback_failures += 1;
                }
            }
            let rb_note = if rollback_failures == 0 {
                format!("rolled back {} previously written file(s)", written.len())
            } else {
                format!(
                    "attempted rollback of {} file(s) ({rollback_failures} failed; use undo IDs {:?})",
                    written.len(),
                    undo_ids
                )
            };
            return Err(EditError::Io(format!(
                "batch write failed on '{display_path}': {err}; {rb_note}"
            )));
        }
        written.push((resolved.clone(), original.clone()));
    }

    // Phase 5: Invalidate delta caches and reindex modified files.
    for (resolved, _, _, _, _, _) in &modified_files {
        if let Some(delta) = env.delta {
            delta.invalidate_path(resolved);
        }
        if let Some(index) = env.index {
            if let Some(slug) = env.scope.slug() {
                index.reindex_file(slug, resolved);
            }
        }
    }

    let files: Vec<FileEditSummary> = modified_files
        .into_iter()
        .zip(file_undo_ids)
        .map(|((_, path, _, _, udiff, hunks), undo_id)| {
            let count = hunks.len();
            let avg_sim = if count > 0 {
                hunks.iter().map(|h| h.similarity).sum::<f64>() / count as f64
            } else {
                0.0
            };
            FileEditSummary {
                path,
                hunks_applied: count,
                avg_similarity: (avg_sim * 1000.0).round() / 1000.0,
                hunks,
                unified_diff: udiff,
                undo_id,
            }
        })
        .collect();

    Ok(BatchEditReport {
        dry_run: false,
        files_modified: files.len(),
        total_hunks,
        batch_undo_id: undo_ids.first().cloned(),
        undo_ids,
        files,
    })
}

/// Write a file atomically via a same-directory temp file, `sync_all`, and rename.
pub async fn atomic_write_cross_platform(target: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("create_dir_all failed: {e}"))?;
        }
    }

    let parent: PathBuf = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let seq = BATCH_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".wire-edit-{}-{seq}.tmp", std::process::id()));

    let write_res = async {
        let mut file = tokio::fs::File::create(&tmp_path).await?;
        file.write_all(bytes).await?;
        file.sync_all().await?;
        file.shutdown().await?;
        drop(file);
        Ok::<(), std::io::Error>(())
    }
    .await;

    if let Err(err) = write_res {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(err.to_string());
    }

    // Retry briefly on Windows sharing violations (AV scanners / indexers).
    let mut last_err = None;
    for attempt in 0..3 {
        match tokio::fs::rename(&tmp_path, target).await {
            Ok(()) => return Ok(()),
            Err(err) => {
                let transient = cfg!(target_os = "windows")
                    && matches!(err.raw_os_error(), Some(5 | 32));
                last_err = Some(err);
                if !transient || attempt == 2 {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(25 * (attempt + 1))).await;
            }
        }
    }

    let _ = tokio::fs::remove_file(&tmp_path).await;
    Err(last_err
        .map(|e| e.to_string())
        .unwrap_or_else(|| "atomic rename failed".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn exact_whitespace_and_fuzzy_matching_tiers() {
        let src = "fn demo() {\n    let count = 10;\n    println!(\"{count}\");\n}\n";

        // Tier 1: Exact
        let exact = EditHunk {
            path: "demo.rs".to_string(),
            old_text: "let count = 10;".to_string(),
            new_text: "let count = 42;".to_string(),
            expected_replacements: Some(1),
            similarity_threshold: None,
            replace_all: None,
        };
        let (out1, h1) = apply_hunk_in_memory(src, "demo.rs", &exact).unwrap();
        assert_eq!(h1[0].match_tier, MatchTier::Exact);
        assert_eq!(h1[0].similarity, 1.0);
        assert!(out1.contains("let count = 42;"));

        // Tier 2: Whitespace / indentation shifted (preserving target 4-space indent)
        let ws = EditHunk {
            path: "demo.rs".to_string(),
            old_text: "let count = 10;   \nprintln!(\"{count}\");".to_string(),
            new_text: "let count = 99;\nprintln!(\"v={count}\");".to_string(),
            expected_replacements: Some(1),
            similarity_threshold: None,
            replace_all: None,
        };
        let (out2, h2) = apply_hunk_in_memory(src, "demo.rs", &ws).unwrap();
        assert_eq!(h2[0].match_tier, MatchTier::Whitespace);
        assert!(out2.contains("    let count = 99;\n    println!(\"v={count}\");"));

        // Tier 3: Fuzzy match above threshold
        let fuzzy_ok = EditHunk {
            path: "demo.rs".to_string(),
            old_text: "    let count = 11;\n    println!(\"{count}\");".to_string(),
            new_text: "    let count = 77;\n    println!(\"{count}\");".to_string(),
            expected_replacements: Some(1),
            similarity_threshold: Some(0.85),
            replace_all: None,
        };
        let (out3, h3) = apply_hunk_in_memory(src, "demo.rs", &fuzzy_ok).unwrap();
        assert_eq!(h3[0].match_tier, MatchTier::Fuzzy);
        assert!(h3[0].similarity >= 0.85);
        assert!(out3.contains("let count = 77;"));

        // Tier 3: Fuzzy match below threshold aborts cleanly
        let fuzzy_fail = EditHunk {
            path: "demo.rs".to_string(),
            old_text: "    let unrelated_symbol = 999;".to_string(),
            new_text: "    let count = 77;".to_string(),
            expected_replacements: Some(1),
            similarity_threshold: Some(0.85),
            replace_all: None,
        };
        assert!(matches!(
            apply_hunk_in_memory(src, "demo.rs", &fuzzy_fail),
            Err(EditError::MatchMismatch { actual: 0, .. })
        ));
    }

    #[test]
    fn preserves_crlf_line_endings() {
        let src = "line one\r\nline two\r\nline three\r\n";
        let hunk = EditHunk {
            path: "win.txt".to_string(),
            old_text: "line two".to_string(),
            new_text: "line TWO\nline TWO.5".to_string(),
            expected_replacements: Some(1),
            similarity_threshold: None,
            replace_all: None,
        };
        let (updated, _) = apply_hunk_in_memory(src, "win.txt", &hunk).unwrap();
        assert_eq!(updated, "line one\r\nline TWO\r\nline TWO.5\r\nline three\r\n");
    }

    #[test]
    fn generates_inline_char_diff_markers() {
        let diff = inline_char_diff("let x = 10;", "let x = 42;");
        assert!(diff.contains("{-10-}"));
        assert!(diff.contains("{+42+}"));
        assert!(diff.starts_with("let x = "));
    }

    #[test]
    fn rejects_expected_replacements_mismatch_with_candidates() {
        let src = "alpha\nbeta\nalpha\n";
        let hunk = EditHunk {
            path: "dup.txt".to_string(),
            old_text: "alpha".to_string(),
            new_text: "omega".to_string(),
            expected_replacements: Some(1),
            similarity_threshold: None,
            replace_all: None,
        };
        let err = apply_hunk_in_memory(src, "dup.txt", &hunk).unwrap_err();
        let msg = err.to_structured_message();
        assert!(msg.contains("\"expected_replacements\": 1"));
        assert!(msg.contains("\"actual_matches\": 2"));
        assert!(msg.contains("\"start_line\": 1"));
        assert!(msg.contains("\"start_line\": 3"));
    }

    #[tokio::test]
    async fn batch_edit_aborts_atomically_when_second_hunk_fails() {
        let dir = tempdir().unwrap();
        let f1 = dir.path().join("a.txt");
        let f2 = dir.path().join("b.txt");
        fs::write(&f1, "hello world\n").unwrap();
        fs::write(&f2, "goodbye world\n").unwrap();

        let scope = AccessScope::Jailed {
            slug: "test".to_string(),
            root: dir.path().to_path_buf(),
        };
        let undo = Arc::new(UndoStore::new(dir.path().join("history")));
        let env = BatchEditEnv {
            scope: &scope,
            sensitive_mode: SensitiveMode::Strict,
            read_only: false,
            route_label: "d/test",
            undo: Some(&undo),
            guard: None,
            delta: None,
            index: None,
        };

        let edits = vec![
            EditHunk {
                path: "a.txt".to_string(),
                old_text: "hello".to_string(),
                new_text: "HELLO".to_string(),
                expected_replacements: Some(1),
                similarity_threshold: None,
                replace_all: None,
            },
            EditHunk {
                path: "b.txt".to_string(),
                old_text: "NONEXISTENT_BLOCK_XYZ".to_string(),
                new_text: "NOPE".to_string(),
                expected_replacements: Some(1),
                similarity_threshold: Some(0.85),
                replace_all: None,
            },
        ];

        assert!(execute_batch_edit(&env, &edits, false, "edit_batch")
            .await
            .is_err());
        // Neither file should have been touched on disk.
        assert_eq!(fs::read_to_string(&f1).unwrap(), "hello world\n");
        assert_eq!(fs::read_to_string(&f2).unwrap(), "goodbye world\n");
        assert_eq!(undo.count_snapshots(), 0);
    }

    #[tokio::test]
    async fn batch_edit_supports_dry_run_and_records_undo_on_write() {
        let dir = tempdir().unwrap();
        let f1 = dir.path().join("code.rs");
        fs::write(&f1, "let a = 1;\nlet b = 2;\n").unwrap();

        let scope = AccessScope::Jailed {
            slug: "test".to_string(),
            root: dir.path().to_path_buf(),
        };
        let undo = Arc::new(UndoStore::new(dir.path().join("history")));
        let env = BatchEditEnv {
            scope: &scope,
            sensitive_mode: SensitiveMode::Strict,
            read_only: false,
            route_label: "d/test",
            undo: Some(&undo),
            guard: None,
            delta: None,
            index: None,
        };

        let edits = vec![
            EditHunk {
                path: "code.rs".to_string(),
                old_text: "let a = 1;".to_string(),
                new_text: "let a = 10;".to_string(),
                expected_replacements: Some(1),
                similarity_threshold: None,
                replace_all: None,
            },
            EditHunk {
                path: "code.rs".to_string(),
                old_text: "let b = 2;".to_string(),
                new_text: "let b = 20;".to_string(),
                expected_replacements: Some(1),
                similarity_threshold: None,
                replace_all: None,
            },
        ];

        let preview = execute_batch_edit(&env, &edits, true, "edit_batch")
            .await
            .unwrap();
        assert!(preview.dry_run);
        assert_eq!(preview.total_hunks, 2);
        assert_eq!(fs::read_to_string(&f1).unwrap(), "let a = 1;\nlet b = 2;\n");

        let applied = execute_batch_edit(&env, &edits, false, "edit_batch")
            .await
            .unwrap();
        assert!(!applied.dry_run);
        assert_eq!(applied.files_modified, 1);
        assert_eq!(applied.total_hunks, 2);
        assert!(applied.batch_undo_id.is_some());
        assert_eq!(fs::read_to_string(&f1).unwrap(), "let a = 10;\nlet b = 20;\n");

        let snap_id = applied.batch_undo_id.unwrap();
        undo.restore_snapshot(&snap_id).unwrap();
        assert_eq!(fs::read_to_string(&f1).unwrap(), "let a = 1;\nlet b = 2;\n");
    }
}
