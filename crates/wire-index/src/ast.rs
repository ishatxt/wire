use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SymbolKind {
    Fn,
    Struct,
    Enum,
    Impl,
    Trait,
    Class,
    Interface,
    Type,
    Const,
    Mod,
}

impl SymbolKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            SymbolKind::Fn => "fn",
            SymbolKind::Struct => "struct",
            SymbolKind::Enum => "enum",
            SymbolKind::Impl => "impl",
            SymbolKind::Trait => "trait",
            SymbolKind::Class => "class",
            SymbolKind::Interface => "interface",
            SymbolKind::Type => "type",
            SymbolKind::Const => "const",
            SymbolKind::Mod => "mod",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SymbolEntry {
    pub kind: SymbolKind,
    pub name: String,
    pub signature: String,
    pub start_line: usize,
    pub end_line: usize,
    pub depth: usize,
}

/// Extract structural code symbols for `rs`, `ts`, `tsx`, `js`, `jsx`, `py`, and `go`
/// using a fast zero-C parser so builds never require native tree-sitter C toolchains.
pub fn extract_symbols(path: &Path, content: &str) -> Vec<SymbolEntry> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "py" => extract_python_symbols(content),
        "rs" => extract_brace_symbols(content, Lang::Rust),
        "ts" | "tsx" | "js" | "jsx" => extract_brace_symbols(content, Lang::JsTs),
        "go" => extract_brace_symbols(content, Lang::Go),
        _ => extract_brace_symbols(content, Lang::Generic),
    }
}

/// Render a token-compressed structural skeleton (~85% smaller than full source files).
pub fn format_ast_map(display_path: &str, symbols: &[SymbolEntry]) -> String {
    if symbols.is_empty() {
        return format!("# AST map: {display_path} (no symbols detected)");
    }
    let mut out = format!("# AST map: {display_path} ({} symbols)\n", symbols.len());
    for sym in symbols {
        let indent = "  ".repeat(sym.depth.min(4));
        out.push_str(&format!(
            "{indent}{} {} [L{}-L{}] — {}\n",
            sym.kind.as_str(),
            sym.name,
            sym.start_line,
            sym.end_line,
            sym.signature
        ));
    }
    out.trim_end().to_string()
}

pub fn read_symbol_span(
    path: &Path,
    content: &str,
    symbol_name: &str,
) -> Option<(SymbolEntry, String)> {
    let symbols = extract_symbols(path, content);
    let sym = symbols.into_iter().find(|s| s.name == symbol_name)?;
    let lines: Vec<&str> = content.lines().collect();
    if sym.start_line == 0 || sym.start_line > lines.len() {
        return None;
    }
    let end = sym.end_line.min(lines.len());
    let mut snippet = String::new();
    for (idx, line) in lines[(sym.start_line - 1)..end].iter().enumerate() {
        snippet.push_str(&format!("{}: {line}\n", sym.start_line + idx));
    }
    Some((sym, snippet))
}

/// Replace the exact line span of `symbol_name` with `new_body`.
pub fn replace_symbol_body(
    path: &Path,
    content: &str,
    symbol_name: &str,
    new_body: &str,
) -> Result<(SymbolEntry, String), String> {
    let symbols = extract_symbols(path, content);
    let Some(sym) = symbols.into_iter().find(|s| s.name == symbol_name) else {
        return Err(format!(
            "symbol '{symbol_name}' not found in {}",
            path.display()
        ));
    };

    let trailing_nl = content.ends_with('\n');
    let lines: Vec<&str> = content.lines().collect();
    if sym.start_line == 0 || sym.start_line > lines.len() {
        return Err(format!("symbol '{symbol_name}' has invalid line span"));
    }
    let end = sym.end_line.min(lines.len());

    let mut out_lines: Vec<String> = Vec::with_capacity(lines.len() + 8);
    for l in &lines[..(sym.start_line - 1)] {
        out_lines.push((*l).to_string());
    }
    for l in new_body.lines() {
        out_lines.push(l.to_string());
    }
    for l in &lines[end..] {
        out_lines.push((*l).to_string());
    }

    let mut updated = out_lines.join("\n");
    if trailing_nl && !updated.ends_with('\n') {
        updated.push('\n');
    }
    Ok((sym, updated))
}

#[derive(Clone, Copy)]
enum Lang {
    Rust,
    JsTs,
    Go,
    Generic,
}

fn extract_brace_symbols(content: &str, lang: Lang) -> Vec<SymbolEntry> {
    let lines: Vec<&str> = content.lines().collect();
    let mut symbols = Vec::new();
    let mut brace_depth = 0usize;

    for (i, raw_line) in lines.iter().enumerate() {
        let trimmed = raw_line.trim();
        let line_no = i + 1;

        if !trimmed.starts_with("//") && !trimmed.starts_with('*') && !trimmed.starts_with("/*") {
            if let Some((kind, name)) = match_brace_decl(trimmed, lang) {
                let end_line = find_brace_block_end(&lines, i);
                let signature = clean_signature(trimmed);
                symbols.push(SymbolEntry {
                    kind,
                    name,
                    signature,
                    start_line: line_no,
                    end_line,
                    depth: brace_depth.min(4),
                });
            }
        }

        let (opens, closes) = count_braces_outside_strings(raw_line);
        brace_depth = brace_depth.saturating_add(opens).saturating_sub(closes);
    }

    symbols
}

fn match_brace_decl(line: &str, lang: Lang) -> Option<(SymbolKind, String)> {
    let mut s = line;
    for prefix in [
        "pub(crate) ",
        "pub(super) ",
        "pub ",
        "export default ",
        "export ",
        "default ",
        "async ",
        "unsafe ",
        "extern \"C\" ",
        "static ",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest;
        }
    }

    match lang {
        Lang::Rust => {
            if let Some(r) = s.strip_prefix("fn ") {
                return Some((SymbolKind::Fn, take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("struct ") {
                return Some((SymbolKind::Struct, take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("enum ") {
                return Some((SymbolKind::Enum, take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("trait ") {
                return Some((SymbolKind::Trait, take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("impl") {
                if r.starts_with([' ', '<']) {
                    let target = r
                        .trim_start()
                        .split('{')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if !target.is_empty() {
                        return Some((SymbolKind::Impl, target));
                    }
                }
            }
            if let Some(r) = s.strip_prefix("type ") {
                return Some((SymbolKind::Type, take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("const ") {
                return Some((SymbolKind::Const, take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("mod ") {
                return Some((SymbolKind::Mod, take_ident(r)?));
            }
            None
        }
        Lang::JsTs => {
            if let Some(r) = s.strip_prefix("function ") {
                return Some((SymbolKind::Fn, take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("class ") {
                return Some((SymbolKind::Class, take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("interface ") {
                return Some((SymbolKind::Interface, take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("type ") {
                return Some((SymbolKind::Type, take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("enum ") {
                return Some((SymbolKind::Enum, take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("const ") {
                if r.contains("=>") {
                    return Some((SymbolKind::Fn, take_ident(r)?));
                }
            }
            None
        }
        Lang::Go => {
            if let Some(r) = s.strip_prefix("func ") {
                let r = if let Some(after_recv) = r.strip_prefix('(') {
                    after_recv
                        .split_once(')')
                        .map(|(_, rest)| rest.trim_start())
                        .unwrap_or(r)
                } else {
                    r
                };
                return Some((SymbolKind::Fn, take_ident(r)?));
            }
            if let Some(r) = s.strip_prefix("type ") {
                let name = take_ident(r)?;
                let kind = if r.contains("struct") {
                    SymbolKind::Struct
                } else if r.contains("interface") {
                    SymbolKind::Interface
                } else {
                    SymbolKind::Type
                };
                return Some((kind, name));
            }
            None
        }
        Lang::Generic => {
            for (kw, kind) in [
                ("fn ", SymbolKind::Fn),
                ("function ", SymbolKind::Fn),
                ("struct ", SymbolKind::Struct),
                ("class ", SymbolKind::Class),
                ("enum ", SymbolKind::Enum),
                ("interface ", SymbolKind::Interface),
            ] {
                if let Some(r) = s.strip_prefix(kw) {
                    return Some((kind, take_ident(r)?));
                }
            }
            None
        }
    }
}

fn extract_python_symbols(content: &str) -> Vec<SymbolEntry> {
    let lines: Vec<&str> = content.lines().collect();
    let mut symbols = Vec::new();

    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parsed = if let Some(r) = trimmed
            .strip_prefix("async def ")
            .or_else(|| trimmed.strip_prefix("def "))
        {
            take_ident(r).map(|name| (SymbolKind::Fn, name))
        } else if let Some(r) = trimmed.strip_prefix("class ") {
            take_ident(r).map(|name| (SymbolKind::Class, name))
        } else {
            None
        };

        if let Some((kind, name)) = parsed {
            let mut end_line = i + 1;
            for (j, next) in lines.iter().enumerate().skip(i + 1) {
                let nt = next.trim_start();
                if nt.is_empty() || nt.starts_with('#') {
                    continue;
                }
                let n_indent = next.len() - nt.len();
                if n_indent <= indent {
                    break;
                }
                end_line = j + 1;
            }
            symbols.push(SymbolEntry {
                kind,
                name,
                signature: clean_signature(trimmed),
                start_line: i + 1,
                end_line,
                depth: indent / 4,
            });
        }
    }

    symbols
}

fn find_brace_block_end(lines: &[&str], start_idx: usize) -> usize {
    let mut depth = 0i32;
    let mut saw_open = false;
    for (j, line) in lines.iter().enumerate().skip(start_idx) {
        let (opens, closes) = count_braces_outside_strings(line);
        if opens > 0 {
            saw_open = true;
        }
        depth += opens as i32 - closes as i32;
        if saw_open && depth <= 0 {
            return j + 1;
        }
        if !saw_open && line.trim_end().ends_with(';') {
            return j + 1;
        }
    }
    lines.len().max(start_idx + 1)
}

fn count_braces_outside_strings(line: &str) -> (usize, usize) {
    let mut opens = 0usize;
    let mut closes = 0usize;
    let mut in_str: Option<char> = None;
    let mut prev = '\0';
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_str.is_none() && c == '/' && chars.get(i + 1) == Some(&'/') {
            break;
        }
        if let Some(q) = in_str {
            if c == q && prev != '\\' {
                in_str = None;
            }
        } else if c == '"' || c == '\'' {
            in_str = Some(c);
        } else if c == '{' {
            opens += 1;
        } else if c == '}' {
            closes += 1;
        }
        prev = c;
        i += 1;
    }
    (opens, closes)
}

fn take_ident(s: &str) -> Option<String> {
    let name: String = s
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$')
        .collect();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

fn clean_signature(line: &str) -> String {
    let trimmed = line.split('{').next().unwrap_or(line).trim();
    if trimmed.chars().count() > 110 {
        let clipped: String = trimmed.chars().take(110).collect();
        format!("{clipped}...")
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_rust_symbols_reads_and_replaces_body() {
        let code = r#"pub struct Server {
    port: u16,
}

impl Server {
    pub fn start(&self) -> u16 {
        self.port
    }
}
"#;
        let path = Path::new("server.rs");
        let syms = extract_symbols(path, code);
        assert!(syms
            .iter()
            .any(|s| s.kind == SymbolKind::Struct && s.name == "Server"));
        assert!(syms
            .iter()
            .any(|s| s.kind == SymbolKind::Fn && s.name == "start"));

        let (_sym, span) = read_symbol_span(path, code, "start").unwrap();
        assert!(span.contains("pub fn start"));

        let (_sym, updated) = replace_symbol_body(
            path,
            code,
            "start",
            "    pub fn start(&self) -> u16 {\n        8080\n    }",
        )
        .unwrap();
        assert!(updated.contains("8080"));
        assert!(updated.contains("pub struct Server"));
    }

    #[test]
    fn extracts_python_and_ts_symbols() {
        let py = "class Worker:\n    def run(self):\n        return 1\n";
        let py_syms = extract_symbols(Path::new("worker.py"), py);
        assert_eq!(py_syms.len(), 2);
        assert_eq!(py_syms[0].name, "Worker");
        assert_eq!(py_syms[1].name, "run");

        let ts = "export interface Config {\n  port: number;\n}\nexport async function boot(c: Config) {\n  return c.port;\n}\n";
        let ts_syms = extract_symbols(Path::new("main.ts"), ts);
        assert!(ts_syms
            .iter()
            .any(|s| s.kind == SymbolKind::Interface && s.name == "Config"));
        assert!(ts_syms
            .iter()
            .any(|s| s.kind == SymbolKind::Fn && s.name == "boot"));
    }
}
