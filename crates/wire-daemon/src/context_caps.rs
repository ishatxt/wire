use serde::Serialize;
use std::fs;
use std::path::Path;
use wire_core::{
    is_sensitive_path, relative_display, truncate_utf8, SensitiveMode, WireConfig,
    DEFAULT_FILE_READ_LINE_LIMIT, DEFAULT_FILE_WRITE_LINE_LIMIT, DEFAULT_MAX_DIR_DEPTH,
    DEFAULT_MAX_DIR_ENTRIES, DEFAULT_MAX_READ_BYTES,
};

/// Maximum number of leading bytes inspected during binary sniffing.
pub const BINARY_PROBE_BYTES: usize = 8_192;
/// Hard ceiling on recursive directory traversal depth even if misconfigured.
const HARD_MAX_DIR_DEPTH: usize = 16;
/// Hard ceiling on directory entries returned in one response.
const HARD_MAX_DIR_ENTRIES: usize = 2_000;

/// Active context-overflow protection limits loaded from `WireConfig`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ContextCaps {
    pub file_read_line_limit: usize,
    pub file_write_line_limit: usize,
    pub max_read_bytes: usize,
    pub max_dir_depth: usize,
    pub max_dir_entries: usize,
}

impl Default for ContextCaps {
    fn default() -> Self {
        Self {
            file_read_line_limit: DEFAULT_FILE_READ_LINE_LIMIT,
            file_write_line_limit: DEFAULT_FILE_WRITE_LINE_LIMIT,
            max_read_bytes: DEFAULT_MAX_READ_BYTES,
            max_dir_depth: DEFAULT_MAX_DIR_DEPTH,
            max_dir_entries: DEFAULT_MAX_DIR_ENTRIES,
        }
    }
}

impl ContextCaps {
    pub fn from_config(cfg: &WireConfig) -> Self {
        Self {
            file_read_line_limit: cfg.file_read_line_limit.max(1),
            file_write_line_limit: cfg.file_write_line_limit.max(1),
            max_read_bytes: cfg.max_read_bytes.max(64),
            max_dir_depth: cfg.max_dir_depth.clamp(1, HARD_MAX_DIR_DEPTH),
            max_dir_entries: cfg.max_dir_entries.clamp(1, HARD_MAX_DIR_ENTRIES),
        }
    }
}

/// Structured metadata returned instead of dumping raw binary bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BinaryInfo {
    pub binary: bool,
    pub path: String,
    pub size_bytes: usize,
    pub format: String,
    pub reason: String,
    pub message: String,
}

/// Sniff up to the first 8,192 bytes of a file for binary signatures, null bytes,
/// invalid UTF-8 sequences, or high control-byte density.
pub fn sniff_binary(bytes: &[u8], path: &Path, display_path: &str) -> Option<BinaryInfo> {
    if bytes.is_empty() {
        return None;
    }

    let probe = &bytes[..bytes.len().min(BINARY_PROBE_BYTES)];
    let is_truncated_probe = bytes.len() > BINARY_PROBE_BYTES;
    let ext_format = guess_format_from_extension(path);

    if let Some(magic_format) = detect_magic_format(probe, path) {
        return Some(build_binary_info(
            display_path,
            bytes.len(),
            magic_format,
            "matched binary magic bytes",
        ));
    }

    if probe.contains(&0) {
        return Some(build_binary_info(
            display_path,
            bytes.len(),
            ext_format.unwrap_or("binary data"),
            "contains null byte (\\0)",
        ));
    }

    if let Err(err) = std::str::from_utf8(probe) {
        // Ignore an incomplete multi-byte character strictly at the probe boundary.
        let benign_split = is_truncated_probe && err.error_len().is_none();
        if !benign_split {
            return Some(build_binary_info(
                display_path,
                bytes.len(),
                ext_format.unwrap_or("binary data"),
                "contains invalid UTF-8 byte sequence",
            ));
        }
    }

    let control_count = probe
        .iter()
        .filter(|&&b| matches!(b, 0x01..=0x08 | 0x0B | 0x0C | 0x0E..=0x1F | 0x7F))
        .count();
    if control_count.saturating_mul(10) > probe.len().saturating_mul(3) {
        return Some(build_binary_info(
            display_path,
            bytes.len(),
            ext_format.unwrap_or("binary data"),
            "high control-byte density",
        ));
    }

    None
}

fn build_binary_info(
    display_path: &str,
    size_bytes: usize,
    format: &str,
    reason: &str,
) -> BinaryInfo {
    let message = format!(
        "Refusing raw text read/edit on binary file '{display_path}' (format: {format}, size: {} bytes, reason: {reason}).",
        format_count(size_bytes)
    );
    BinaryInfo {
        binary: true,
        path: display_path.to_string(),
        size_bytes,
        format: format.to_string(),
        reason: reason.to_string(),
        message,
    }
}

fn detect_magic_format(probe: &[u8], path: &Path) -> Option<&'static str> {
    if probe.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("PNG image");
    }
    if probe.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("JPEG image");
    }
    if probe.starts_with(b"GIF87a") || probe.starts_with(b"GIF89a") {
        return Some("GIF image");
    }
    if probe.len() >= 12 && &probe[0..4] == b"RIFF" && &probe[8..12] == b"WEBP" {
        return Some("WebP image");
    }
    if probe.starts_with(b"%PDF-") {
        return Some("PDF document");
    }
    if probe.starts_with(b"PK\x03\x04")
        || probe.starts_with(b"PK\x05\x06")
        || probe.starts_with(b"PK\x07\x08")
    {
        return Some(match extension_lower(path).as_deref() {
            Some("docx") => "Word document (DOCX/ZIP)",
            Some("xlsx") => "Excel workbook (XLSX/ZIP)",
            Some("pptx") => "PowerPoint presentation (PPTX/ZIP)",
            Some("jar") => "Java archive (JAR/ZIP)",
            Some("apk") => "Android package (APK/ZIP)",
            Some("ods") => "OpenDocument spreadsheet (ODS/ZIP)",
            _ => "ZIP archive",
        });
    }
    if probe.starts_with(&[0x1F, 0x8B]) {
        return Some("gzip archive");
    }
    if probe.starts_with(&[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]) {
        return Some("7-Zip archive");
    }
    if probe.starts_with(b"SQLite format 3\0") {
        return Some("SQLite database");
    }
    if probe.starts_with(&[0x7F, b'E', b'L', b'F']) {
        return Some("ELF executable/library");
    }
    if probe.starts_with(&[0x00, b'a', b's', b'm']) {
        return Some("WebAssembly module");
    }
    if probe.starts_with(&[0xCA, 0xFE, 0xBA, 0xBE])
        || probe.starts_with(&[0xFE, 0xED, 0xFA, 0xCE])
        || probe.starts_with(&[0xFE, 0xED, 0xFA, 0xCF])
        || probe.starts_with(&[0xCF, 0xFA, 0xED, 0xFE])
        || probe.starts_with(&[0xCE, 0xFA, 0xED, 0xFE])
    {
        return Some("Mach-O binary");
    }
    if probe.starts_with(b"MZ")
        && (probe.contains(&0)
            || matches!(
                extension_lower(path).as_deref(),
                Some("exe" | "dll" | "sys" | "ocx" | "msi")
            ))
    {
        return Some("Windows PE executable/library");
    }
    if probe.starts_with(b"OggS") {
        return Some("Ogg media");
    }
    if probe.starts_with(b"fLaC") {
        return Some("FLAC audio");
    }
    if probe.starts_with(b"ID3")
        && (probe.contains(&0) || extension_lower(path).as_deref() == Some("mp3"))
    {
        return Some("MP3 audio");
    }
    None
}

fn extension_lower(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
}

fn guess_format_from_extension(path: &Path) -> Option<&'static str> {
    match extension_lower(path)?.as_str() {
        "png" => Some("PNG image"),
        "jpg" | "jpeg" => Some("JPEG image"),
        "gif" => Some("GIF image"),
        "webp" => Some("WebP image"),
        "bmp" => Some("BMP image"),
        "ico" => Some("icon image"),
        "pdf" => Some("PDF document"),
        "zip" => Some("ZIP archive"),
        "gz" | "tgz" => Some("gzip archive"),
        "tar" => Some("TAR archive"),
        "7z" => Some("7-Zip archive"),
        "xz" => Some("XZ archive"),
        "zst" => Some("Zstandard archive"),
        "db" | "sqlite" | "sqlite3" => Some("SQLite database"),
        "exe" | "dll" | "sys" => Some("Windows PE binary"),
        "so" | "elf" | "bin" | "o" | "a" => Some("binary object/executable"),
        "wasm" => Some("WebAssembly module"),
        "docx" => Some("Word document"),
        "xlsx" | "xls" | "ods" => Some("spreadsheet"),
        "pptx" => Some("presentation"),
        "mp3" | "wav" | "flac" | "ogg" | "m4a" => Some("audio file"),
        "mp4" | "mkv" | "webm" | "mov" | "avi" => Some("video file"),
        "ttf" | "otf" | "woff" | "woff2" => Some("font file"),
        _ => None,
    }
}

/// Paginated file read output with line-boundary truncation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaginatedRead {
    pub text: String,
    pub start_line: usize,
    pub end_line: usize,
    pub total_lines: usize,
    pub next_offset: Option<usize>,
    pub truncated: bool,
}

/// Format an unsigned integer with comma thousands separators (e.g., `1842` -> `"1,842"`).
pub fn format_count(n: usize) -> String {
    let digits = n.to_string();
    let len = digits.len();
    if len <= 3 {
        return digits;
    }
    let mut out = String::with_capacity(len + len / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Split content into logical lines preserving line count without trailing blank artifacts.
pub fn split_lines_logical(raw: &str) -> Vec<&str> {
    if raw.is_empty() {
        return Vec::new();
    }
    raw.lines().collect()
}

/// Paginate a UTF-8 file cleanly on line boundaries under `file_read_line_limit` and `max_read_bytes`.
pub fn paginate_read(
    raw: &str,
    rel: &str,
    offset: Option<usize>,
    limit: Option<usize>,
    end_line: Option<usize>,
    caps: &ContextCaps,
    numbered: bool,
) -> Result<PaginatedRead, String> {
    let lines = split_lines_logical(raw);
    let total_lines = lines.len();
    let start = offset.unwrap_or(1).max(1);

    if total_lines == 0 {
        return Ok(PaginatedRead {
            text: format!("# {rel} (0 lines)"),
            start_line: 0,
            end_line: 0,
            total_lines: 0,
            next_offset: None,
            truncated: false,
        });
    }

    if start > total_lines {
        return Ok(PaginatedRead {
            text: format!(
                "# {rel} (0 lines in range, {} total — offset {start} is past EOF)",
                format_count(total_lines)
            ),
            start_line: start,
            end_line: total_lines,
            total_lines,
            next_offset: None,
            truncated: false,
        });
    }

    if let Some(end) = end_line {
        if start > end {
            return Err(format!("offset/start_line ({start}) must be <= end_line ({end})"));
        }
    }

    let line_cap = limit
        .unwrap_or(caps.file_read_line_limit)
        .clamp(1, caps.file_read_line_limit);
    let max_end_by_req = end_line
        .map(|e| e.min(total_lines))
        .unwrap_or(total_lines);
    let max_end_by_cap = start.saturating_add(line_cap).saturating_sub(1).min(total_lines);
    let target_end = max_end_by_req.min(max_end_by_cap);

    let mut body = String::new();
    let mut emitted_end = start.saturating_sub(1);
    let mut byte_capped = false;

    for (idx, line) in lines[(start - 1)..target_end].iter().enumerate() {
        let line_no = start + idx;
        let formatted = if numbered {
            format!("{line_no}: {line}\n")
        } else {
            format!("{line}\n")
        };

        if !body.is_empty() && body.len().saturating_add(formatted.len()) > caps.max_read_bytes {
            byte_capped = true;
            break;
        }

        if body.is_empty() && formatted.len() > caps.max_read_bytes {
            let clipped = truncate_utf8(&formatted, caps.max_read_bytes);
            body.push_str(clipped);
            if !body.ends_with('\n') {
                body.push('\n');
            }
            emitted_end = line_no;
            byte_capped = true;
            break;
        }

        body.push_str(&formatted);
        emitted_end = line_no;
    }

    let truncated = byte_capped || emitted_end < total_lines;
    let next_offset = if truncated && emitted_end < total_lines {
        Some(emitted_end + 1)
    } else {
        None
    };

    let header = if emitted_end == start && total_lines == 1 && !truncated {
        format!("# {rel} (1 line)")
    } else {
        format!(
            "# {rel} (lines {}–{} of {})",
            format_count(start),
            format_count(emitted_end),
            format_count(total_lines)
        )
    };

    let text = if let Some(next) = next_offset {
        format!(
            "{header}\n{body}\nShowing lines {}–{} of {} (truncated at limit) — pass offset={next} to read more.",
            format_count(start),
            format_count(emitted_end),
            format_count(total_lines)
        )
    } else {
        format!("{header}\n{body}")
    };

    Ok(PaginatedRead {
        text,
        start_line: start,
        end_line: emitted_end,
        total_lines,
        next_offset,
        truncated,
    })
}

/// Reject oversized full-file overwrites unless `allow_large_write` is explicitly enabled.
pub fn check_write_line_limit(
    content: &str,
    rel: &str,
    caps: &ContextCaps,
    allow_large_write: bool,
) -> Result<(), String> {
    if allow_large_write {
        return Ok(());
    }
    let line_count = split_lines_logical(content).len();
    if line_count > caps.file_write_line_limit {
        return Err(format!(
            "Refusing full-file overwrite of '{rel}': {} lines exceeds file_write_line_limit ({}). Use surgical edits (`edit_file` / `edit_batch`) or chunked writes, or pass `allow_large_write: true` if a full rewrite is intended.",
            format_count(line_count),
            format_count(caps.file_write_line_limit)
        ));
    }
    Ok(())
}

/// Structured directory listing result with depth/entry caps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DirListResult {
    pub path: String,
    pub entries: Vec<String>,
    pub truncated: bool,
    pub returned_entries: usize,
    pub total_seen_or_capped: usize,
    pub max_depth: usize,
    pub max_entries: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// Recursively list directory contents while strictly enforcing `max_depth` and `max_dir_entries`.
#[allow(clippy::too_many_arguments)]
pub fn list_dir_capped(
    dir: &Path,
    base_dir: &Path,
    rel: &str,
    max_depth: Option<usize>,
    max_entries: Option<usize>,
    show_hidden: bool,
    sensitive_mode: SensitiveMode,
    caps: &ContextCaps,
) -> Result<DirListResult, std::io::Error> {
    let eff_depth = max_depth
        .unwrap_or(caps.max_dir_depth)
        .clamp(1, HARD_MAX_DIR_DEPTH);
    let eff_entries = max_entries
        .unwrap_or(caps.max_dir_entries)
        .clamp(1, caps.max_dir_entries);

    let mut entries = Vec::new();
    let mut total_seen = 0usize;
    let mut truncated = false;

    walk_dir_recursive(
        dir,
        dir,
        base_dir,
        1,
        eff_depth,
        eff_entries,
        show_hidden,
        sensitive_mode,
        &mut entries,
        &mut total_seen,
        &mut truncated,
    )?;

    let returned_entries = entries.len();
    let hint = if truncated {
        Some(format!(
            "Directory listing stopped safely (max_depth={eff_depth}, max_entries={eff_entries}). Narrow `path` or pass a smaller/targeted `max_depth`."
        ))
    } else {
        None
    };

    Ok(DirListResult {
        path: rel.to_string(),
        entries,
        truncated,
        returned_entries,
        total_seen_or_capped: total_seen,
        max_depth: eff_depth,
        max_entries: eff_entries,
        hint,
    })
}

#[allow(clippy::too_many_arguments)]
fn walk_dir_recursive(
    root_dir: &Path,
    current_dir: &Path,
    base_dir: &Path,
    depth: usize,
    max_depth: usize,
    max_entries: usize,
    show_hidden: bool,
    sensitive_mode: SensitiveMode,
    out: &mut Vec<String>,
    total_seen: &mut usize,
    truncated: &mut bool,
) -> Result<(), std::io::Error> {
    let mut children = Vec::new();
    for item in fs::read_dir(current_dir)? {
        let Ok(entry) = item else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        if name == ".git" || name == "node_modules" || name == "target" {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        // Skip symlinks so listings never wander outside Repo Jails or loop forever.
        if ft.is_symlink() {
            continue;
        }
        children.push((entry.path(), name, ft.is_dir()));
    }

    children.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));

    for (entry_path, _name, is_dir) in children {
        *total_seen = total_seen.saturating_add(1);
        if out.len() >= max_entries {
            *truncated = true;
            return Ok(());
        }

        let display_rel = relative_display(base_dir, &entry_path);
        let local_rel = relative_display(root_dir, &entry_path);
        let protected = is_sensitive_path(&display_rel, sensitive_mode)
            || is_sensitive_path(&entry_path.to_string_lossy(), sensitive_mode);

        if is_dir {
            if protected {
                out.push(format!("{local_rel}/ [protected]"));
                continue;
            }
            out.push(format!("{local_rel}/"));
            if depth < max_depth {
                walk_dir_recursive(
                    root_dir,
                    &entry_path,
                    base_dir,
                    depth + 1,
                    max_depth,
                    max_entries,
                    show_hidden,
                    sensitive_mode,
                    out,
                    total_seen,
                    truncated,
                )?;
                if out.len() >= max_entries && *truncated {
                    return Ok(());
                }
            } else if dir_has_visible_child(&entry_path, show_hidden) {
                *truncated = true;
            }
        } else if protected {
            out.push(format!("{local_rel} [protected]"));
        } else {
            let size = fs::metadata(&entry_path).map(|m| m.len()).unwrap_or(0);
            out.push(format!("{local_rel} ({})", format_bytes(size)));
        }
    }

    Ok(())
}

fn dir_has_visible_child(dir: &Path, show_hidden: bool) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    for item in rd.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        return true;
    }
    false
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

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn config_defaults_deserialize_from_legacy_json() {
        let legacy: WireConfig = serde_json::from_str(r#"{"mcp_port": 55555}"#).unwrap();
        let caps = ContextCaps::from_config(&legacy);
        assert_eq!(caps.file_read_line_limit, 400);
        assert_eq!(caps.file_write_line_limit, 600);
        assert_eq!(caps.max_read_bytes, 131_072);
        assert_eq!(caps.max_dir_depth, 4);
        assert_eq!(caps.max_dir_entries, 200);
    }

    #[test]
    fn sniffs_binary_null_and_magic_bytes_while_allowing_utf8() {
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
        let elf = b"\x7fELF\x02\x01\x01\x00\x00\x00\x00\x00";
        let pe = b"MZ\x90\x00\x03\x00\x00\x00";
        let nul_txt = b"hello\0world";
        let utf8 = "fn main() { println!(\"hello €\"); }\n".as_bytes();

        let png_info = sniff_binary(png, Path::new("img.png"), "img.png").unwrap();
        assert!(png_info.binary);
        assert!(png_info.format.contains("PNG"));

        let elf_info = sniff_binary(elf, Path::new("app"), "app").unwrap();
        assert!(elf_info.format.contains("ELF"));

        let pe_info = sniff_binary(pe, Path::new("app.exe"), "app.exe").unwrap();
        assert!(pe_info.format.contains("PE"));

        let nul_info = sniff_binary(nul_txt, Path::new("data.dat"), "data.dat").unwrap();
        assert!(nul_info.reason.contains("null"));

        assert!(sniff_binary(utf8, Path::new("main.rs"), "main.rs").is_none());
    }

    #[test]
    fn allows_split_utf8_char_at_8k_probe_boundary() {
        let mut bytes = vec![b'a'; BINARY_PROBE_BYTES - 1];
        bytes.extend_from_slice("€tail".as_bytes());
        assert!(sniff_binary(&bytes, Path::new("long.txt"), "long.txt").is_none());
    }

    #[test]
    fn paginates_read_with_cursor_footer() {
        let mut raw = String::new();
        for i in 1..=1_842 {
            raw.push_str(&format!("line {i}\n"));
        }
        let caps = ContextCaps::default();
        let page = paginate_read(&raw, "big.log", None, None, None, &caps, true).unwrap();

        assert!(page.truncated);
        assert_eq!(page.start_line, 1);
        assert_eq!(page.end_line, 400);
        assert_eq!(page.total_lines, 1_842);
        assert_eq!(page.next_offset, Some(401));
        assert!(page.text.contains(
            "Showing lines 1–400 of 1,842 (truncated at limit) — pass offset=401 to read more."
        ));

        let page2 = paginate_read(&raw, "big.log", Some(401), Some(20), None, &caps, true).unwrap();
        assert_eq!(page2.start_line, 401);
        assert_eq!(page2.end_line, 420);
        assert_eq!(page2.next_offset, Some(421));
    }

    #[test]
    fn enforces_write_line_limit_and_dir_caps() {
        let caps = ContextCaps {
            file_write_line_limit: 5,
            max_dir_depth: 1,
            max_dir_entries: 3,
            ..ContextCaps::default()
        };
        assert!(check_write_line_limit("1\n2\n3\n4\n5\n6\n", "a.rs", &caps, false).is_err());
        assert!(check_write_line_limit("1\n2\n3\n4\n5\n6\n", "a.rs", &caps, true).is_ok());

        let dir = tempdir().unwrap();
        fs::create_dir_all(dir.path().join("sub/deep")).unwrap();
        fs::write(dir.path().join("sub/deep/leaf.txt"), "hi").unwrap();
        fs::write(dir.path().join("a.txt"), "1").unwrap();
        fs::write(dir.path().join("b.txt"), "2").unwrap();
        fs::write(dir.path().join("c.txt"), "3").unwrap();

        let res = list_dir_capped(
            dir.path(),
            dir.path(),
            ".",
            None,
            None,
            false,
            SensitiveMode::Strict,
            &caps,
        )
        .unwrap();
        assert!(res.truncated);
        assert_eq!(res.returned_entries, 3);
        assert!(res.hint.is_some());
    }
}
