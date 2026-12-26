/// Trim oversized text keeping the first 25% and last 75% on UTF-8 char boundaries.
pub fn trim_output(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    if max_bytes < 64 {
        let mut end = max_bytes.min(text.len());
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        return text[..end].to_string();
    }

    let head_budget = max_bytes / 4;
    let tail_budget = max_bytes - head_budget;

    let mut head_end = head_budget.min(text.len());
    while head_end > 0 && !text.is_char_boundary(head_end) {
        head_end -= 1;
    }

    let mut tail_start = text.len().saturating_sub(tail_budget);
    while tail_start < text.len() && !text.is_char_boundary(tail_start) {
        tail_start += 1;
    }

    if tail_start <= head_end {
        return text.to_string();
    }

    let dropped = tail_start - head_end;
    let mut out = String::with_capacity(head_end + (text.len() - tail_start) + 64);
    out.push_str(&text[..head_end]);
    out.push_str(&format!("\n... [truncated {dropped} bytes] ...\n"));
    out.push_str(&text[tail_start..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_output_keeps_short_text_unchanged() {
        let short = "hello wire\nline 2";
        assert_eq!(trim_output(short, 1024), short);
    }

    #[test]
    fn trim_output_preserves_25_head_and_75_tail_utf8_safe() {
        let head_part = "H".repeat(200);
        let mid_part = "é".repeat(500);
        let tail_part = "T".repeat(400);
        let input = format!("{head_part}{mid_part}{tail_part}");

        let trimmed = trim_output(&input, 400);
        assert!(trimmed.contains("... [truncated "));
        assert!(trimmed.starts_with(&"H".repeat(100)));
        assert!(trimmed.ends_with(&"T".repeat(300)));
        assert!(trimmed.is_char_boundary(trimmed.len()));
    }
}
