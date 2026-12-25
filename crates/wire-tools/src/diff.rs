use std::fmt::Write;

const CONTEXT_LINES: usize = 3;
const MAX_LCS_CELLS: usize = 250_000;
const MAX_DIFF_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiffOp<'a> {
    Equal(usize, usize, &'a str),
    Delete(usize, &'a str),
    Insert(usize, &'a str),
}

/// Produce a compact unified diff between `old` and `new` using `display_path` as the label.
pub fn unified_diff(display_path: &str, old: &str, new: &str) -> String {
    if old == new {
        return String::new();
    }

    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();

    let mut prefix = 0usize;
    let max_prefix = old_lines.len().min(new_lines.len());
    while prefix < max_prefix && old_lines[prefix] == new_lines[prefix] {
        prefix += 1;
    }

    let mut old_end = old_lines.len();
    let mut new_end = new_lines.len();
    while old_end > prefix
        && new_end > prefix
        && old_lines[old_end - 1] == new_lines[new_end - 1]
    {
        old_end -= 1;
        new_end -= 1;
    }

    let mut out = String::new();
    let _ = writeln!(out, "--- a/{display_path}");
    let _ = writeln!(out, "+++ b/{display_path}");

    let mid_old = &old_lines[prefix..old_end];
    let mid_new = &new_lines[prefix..new_end];

    if mid_old.len().saturating_mul(mid_new.len()) <= MAX_LCS_CELLS {
        let mut ops: Vec<DiffOp<'_>> = Vec::with_capacity(old_lines.len() + new_lines.len());
        for (i, line) in old_lines[..prefix].iter().enumerate() {
            ops.push(DiffOp::Equal(i, i, line));
        }
        append_lcs_ops(mid_old, mid_new, prefix, prefix, &mut ops);
        for k in 0..(old_lines.len() - old_end) {
            ops.push(DiffOp::Equal(
                old_end + k,
                new_end + k,
                old_lines[old_end + k],
            ));
        }
        format_hunks(&ops, &mut out);
    } else {
        // Fallback single-hunk diff for very large edits to stay fast and memory-bounded.
        let ctx_start = prefix.saturating_sub(CONTEXT_LINES);
        let old_ctx_end = (old_end + CONTEXT_LINES).min(old_lines.len());
        let new_ctx_end = (new_end + CONTEXT_LINES).min(new_lines.len());
        let old_len = old_ctx_end - ctx_start;
        let new_len = new_ctx_end - ctx_start;
        let _ = writeln!(
            out,
            "@@ -{},{} +{},{} @@",
            hunk_start(ctx_start, old_len),
            old_len,
            hunk_start(ctx_start, new_len),
            new_len
        );
        for line in &old_lines[ctx_start..prefix] {
            let _ = writeln!(out, " {line}");
        }
        for line in mid_old {
            let _ = writeln!(out, "-{line}");
        }
        for line in mid_new {
            let _ = writeln!(out, "+{line}");
        }
        for line in &old_lines[old_end..old_ctx_end] {
            let _ = writeln!(out, " {line}");
        }
    }

    if out.len() > MAX_DIFF_BYTES {
        let truncated = wire_core::truncate_utf8(&out, MAX_DIFF_BYTES);
        let mut s = truncated.to_string();
        s.push_str("\n... [diff truncated]\n");
        return s;
    }

    out
}

fn append_lcs_ops<'a>(
    a: &[&'a str],
    b: &[&'a str],
    a_offset: usize,
    b_offset: usize,
    out: &mut Vec<DiffOp<'a>>,
) {
    let m = a.len();
    let n = b.len();
    let stride = n + 1;
    let mut dp = vec![0u32; (m + 1) * stride];

    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i * stride + j] = if a[i] == b[j] {
                dp[(i + 1) * stride + j + 1] + 1
            } else {
                dp[(i + 1) * stride + j].max(dp[i * stride + j + 1])
            };
        }
    }

    let mut i = 0;
    let mut j = 0;
    while i < m && j < n {
        if a[i] == b[j] {
            out.push(DiffOp::Equal(a_offset + i, b_offset + j, a[i]));
            i += 1;
            j += 1;
        } else if dp[(i + 1) * stride + j] >= dp[i * stride + j + 1] {
            out.push(DiffOp::Delete(a_offset + i, a[i]));
            i += 1;
        } else {
            out.push(DiffOp::Insert(b_offset + j, b[j]));
            j += 1;
        }
    }
    while i < m {
        out.push(DiffOp::Delete(a_offset + i, a[i]));
        i += 1;
    }
    while j < n {
        out.push(DiffOp::Insert(b_offset + j, b[j]));
        j += 1;
    }
}

fn format_hunks(ops: &[DiffOp<'_>], out: &mut String) {
    let changed: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter_map(|(idx, op)| match op {
            DiffOp::Equal(..) => None,
            DiffOp::Delete(..) | DiffOp::Insert(..) => Some(idx),
        })
        .collect();

    if changed.is_empty() {
        return;
    }

    let mut group_start = 0usize;
    while group_start < changed.len() {
        let mut group_end = group_start;
        while group_end + 1 < changed.len()
            && changed[group_end + 1] <= changed[group_end] + CONTEXT_LINES * 2 + 1
        {
            group_end += 1;
        }

        let start_idx = changed[group_start].saturating_sub(CONTEXT_LINES);
        let end_idx = (changed[group_end] + CONTEXT_LINES + 1).min(ops.len());
        let slice = &ops[start_idx..end_idx];

        let mut old_start: Option<usize> = None;
        let mut new_start: Option<usize> = None;
        let mut old_count = 0usize;
        let mut new_count = 0usize;

        for op in slice {
            match *op {
                DiffOp::Equal(o, n, _) => {
                    if old_start.is_none() {
                        old_start = Some(o);
                    }
                    if new_start.is_none() {
                        new_start = Some(n);
                    }
                    old_count += 1;
                    new_count += 1;
                }
                DiffOp::Delete(o, _) => {
                    if old_start.is_none() {
                        old_start = Some(o);
                    }
                    old_count += 1;
                }
                DiffOp::Insert(n, _) => {
                    if new_start.is_none() {
                        new_start = Some(n);
                    }
                    new_count += 1;
                }
            }
        }

        let os = old_start.unwrap_or(0);
        let ns = new_start.unwrap_or(0);
        let _ = writeln!(
            out,
            "@@ -{},{} +{},{} @@",
            hunk_start(os, old_count),
            old_count,
            hunk_start(ns, new_count),
            new_count
        );

        for op in slice {
            match *op {
                DiffOp::Equal(_, _, line) => {
                    let _ = writeln!(out, " {line}");
                }
                DiffOp::Delete(_, line) => {
                    let _ = writeln!(out, "-{line}");
                }
                DiffOp::Insert(_, line) => {
                    let _ = writeln!(out, "+{line}");
                }
            }
        }

        group_start = group_end + 1;
    }
}

fn hunk_start(zero_based: usize, count: usize) -> usize {
    if count == 0 {
        zero_based
    } else {
        zero_based + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_compact_hunk_for_single_line_edit() {
        let old = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";
        let new = "1\n2\n3\n4\n5\nSIX\n7\n8\n9\n10\n";
        let diff = unified_diff("nums.txt", old, new);
        assert!(diff.contains("--- a/nums.txt"));
        assert!(diff.contains("+++ b/nums.txt"));
        assert!(diff.contains("-6"));
        assert!(diff.contains("+SIX"));
        assert!(!diff.contains(" 1\n"));
        assert!(!diff.contains(" 10\n"));
    }

    #[test]
    fn returns_empty_when_identical() {
        assert!(unified_diff("a.txt", "same\n", "same\n").is_empty());
    }
}
