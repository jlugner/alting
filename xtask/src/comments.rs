use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ra_ap_rustc_lexer::{tokenize, TokenKind};

#[derive(Debug, PartialEq, Eq)]
pub struct Offence {
    pub line: u32,
    pub col: u32,
}

#[derive(Clone, Copy)]
pub enum Lang {
    Rust,
    Swift,
    Shell,
    Sql,
}

pub fn comment_offences(src: &str, lang: Lang, path: &Path) -> Vec<Offence> {
    match lang {
        Lang::Rust => rust_offences(src, path),
        Lang::Swift => swift_offences(src, path),
        Lang::Shell => shell_offences(src),
        Lang::Sql => sql_offences(src),
    }
}

pub fn format_offence(rel: &str, offence: &Offence) -> String {
    format!(
        "{rel}:{}:{}: comment not allowed; remove it (shell may keep only #! shebang)",
        offence.line, offence.col
    )
}

pub fn scan_workspace(root: &Path) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    collect_files(root, root, &mut files)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = Vec::new();
    for (rel, path) in files {
        let bytes = fs::read(&path).map_err(|err| io_message(&path, &err))?;
        let src = String::from_utf8(bytes).map_err(|_| format!("invalid UTF-8 in {rel}"))?;
        let lang = lang_for_rel(&rel).ok_or_else(|| format!("unscanned path {rel}"))?;
        for offence in comment_offences(&src, lang, &path) {
            out.push(format_offence(&rel, &offence));
        }
    }
    Ok(out)
}

fn lang_for_rel(rel: &str) -> Option<Lang> {
    if rel.ends_with(".rs") {
        Some(Lang::Rust)
    } else if rel.ends_with(".swift") {
        Some(Lang::Swift)
    } else if rel.ends_with(".sql") {
        Some(Lang::Sql)
    } else if rel.ends_with(".sh") || rel.starts_with("bin/") {
        Some(Lang::Shell)
    } else {
        None
    }
}

pub fn run(root: &Path) -> ExitCode {
    match scan_workspace(root) {
        Ok(lines) => {
            for line in &lines {
                println!("{line}");
            }
            if lines.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(err) => {
            eprintln!("xtask error: {err}");
            ExitCode::FAILURE
        }
    }
}

const GENERATED_REL_PATHS: &[&str] = &["apps/apple/Sources/AltingFFI/alting_core.swift"];

fn is_generated(rel: &str) -> bool {
    GENERATED_REL_PATHS.contains(&rel)
}

fn tooling_allows(path: &Path, line: u32, col: u32, text_at_slash: &str) -> bool {
    line == 1
        && col == 1
        && path.file_name().and_then(|name| name.to_str()) == Some("Package.swift")
        && text_at_slash.starts_with("// swift-tools-version:")
}

struct Loc {
    line: u32,
    col: u32,
    cr: bool,
}

fn advance(text: &str, loc: &mut Loc) {
    for ch in text.chars() {
        if ch == '\n' && loc.cr {
            loc.cr = false;
            continue;
        }
        loc.cr = ch == '\r';
        if ch == '\n' || ch == '\r' {
            loc.line += 1;
            loc.col = 1;
        } else {
            loc.col += 1;
        }
    }
}

fn rust_offences(src: &str, path: &Path) -> Vec<Offence> {
    let mut offences = Vec::new();
    let mut loc = Loc {
        line: 1,
        col: 1,
        cr: false,
    };
    let mut offset = 0usize;
    for token in tokenize(src) {
        let len = token.len as usize;
        let banned = matches!(
            token.kind,
            TokenKind::LineComment { doc_style: None }
                | TokenKind::BlockComment {
                    doc_style: None,
                    ..
                }
        );
        if banned && !tooling_allows(path, loc.line, loc.col, &src[offset..]) {
            offences.push(Offence {
                line: loc.line,
                col: loc.col,
            });
        }
        let end = offset + len;
        advance(&src[offset..end], &mut loc);
        offset = end;
    }
    offences
}

#[derive(Clone, Copy)]
enum Frame {
    Line,
    Block { depth: u32 },
    String { hashes: usize, multiline: bool },
    Interp { parens: u32 },
}

struct Cursor<'a> {
    src: &'a str,
    pos: usize,
    line: u32,
    col: u32,
}

impl<'a> Cursor<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            pos: 0,
            line: 1,
            col: 1,
        }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn starts_with(&self, prefix: &str) -> bool {
        self.rest().starts_with(prefix)
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        if ch == '\r' {
            if self.rest().starts_with('\n') {
                self.pos += 1;
            }
            self.line += 1;
            self.col = 1;
        } else if ch == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(ch)
    }

    fn bump_ascii(&mut self, n: usize) {
        for _ in 0..n {
            if self.bump().is_none() {
                break;
            }
        }
    }
}

fn is_doc_line(rest: &str) -> bool {
    if rest.starts_with("///") {
        !rest.starts_with("////")
    } else {
        rest.starts_with("//!")
    }
}

fn is_doc_block(rest: &str) -> bool {
    if rest.starts_with("/*!") {
        true
    } else if let Some(after) = rest.strip_prefix("/**") {
        !matches!(after.chars().next(), Some('*' | '/'))
    } else {
        false
    }
}

fn closer_len(rest: &str, hashes: usize, multiline: bool) -> Option<usize> {
    let quotes = if multiline { 3 } else { 1 };
    let bytes = rest.as_bytes();
    if bytes.len() < quotes + hashes {
        return None;
    }
    if bytes[..quotes].iter().any(|byte| *byte != b'"') {
        return None;
    }
    if bytes[quotes..quotes + hashes]
        .iter()
        .any(|byte| *byte != b'#')
    {
        return None;
    }
    Some(quotes + hashes)
}

fn escape_len(rest: &str, hashes: usize) -> Option<usize> {
    let bytes = rest.as_bytes();
    if bytes.first().copied() != Some(b'\\') {
        return None;
    }
    if bytes.len() < 1 + hashes {
        return None;
    }
    if bytes[1..1 + hashes].iter().any(|byte| *byte != b'#') {
        return None;
    }
    Some(1 + hashes)
}

fn open_string(cur: &mut Cursor<'_>, stack: &mut Vec<Frame>) -> bool {
    let rest = cur.rest();
    let hashes = rest.bytes().take_while(|byte| *byte == b'#').count();
    let after = &rest[hashes..];
    let multiline = after.starts_with("\"\"\"");
    let single = !multiline && after.starts_with('"');
    if !multiline && !single {
        return false;
    }
    let quotes = if multiline { 3 } else { 1 };
    cur.bump_ascii(hashes + quotes);
    stack.push(Frame::String { hashes, multiline });
    true
}

fn note_comment(
    cur: &mut Cursor<'_>,
    stack: &mut Vec<Frame>,
    offences: &mut Vec<Offence>,
    path: &Path,
) {
    let line = cur.starts_with("//");
    let doc = if line {
        is_doc_line(cur.rest())
    } else {
        is_doc_block(cur.rest())
    };
    if !doc && !tooling_allows(path, cur.line, cur.col, cur.rest()) {
        offences.push(Offence {
            line: cur.line,
            col: cur.col,
        });
    }
    if line {
        stack.push(Frame::Line);
    } else {
        cur.bump();
        cur.bump();
        stack.push(Frame::Block { depth: 1 });
    }
}

fn swift_offences(src: &str, path: &Path) -> Vec<Offence> {
    let mut cur = Cursor::new(src);
    let mut stack: Vec<Frame> = Vec::new();
    let mut offences = Vec::new();
    while cur.pos < src.len() {
        let top = stack.last().copied();
        match top {
            Some(Frame::Line) => {
                if matches!(cur.peek(), Some('\n' | '\r')) {
                    stack.pop();
                } else if cur.bump().is_none() {
                    break;
                }
            }
            Some(Frame::Block { depth }) => {
                if cur.starts_with("/*") {
                    cur.bump();
                    cur.bump();
                    if let Some(Frame::Block { depth }) = stack.last_mut() {
                        *depth += 1;
                    }
                } else if cur.starts_with("*/") {
                    cur.bump();
                    cur.bump();
                    if depth == 1 {
                        stack.pop();
                    } else if let Some(Frame::Block { depth }) = stack.last_mut() {
                        *depth -= 1;
                    }
                } else if cur.bump().is_none() {
                    break;
                }
            }
            Some(Frame::String { hashes, multiline }) => {
                if let Some(n) = closer_len(cur.rest(), hashes, multiline) {
                    cur.bump_ascii(n);
                    stack.pop();
                } else if let Some(n) = escape_len(cur.rest(), hashes) {
                    let interpolated = cur.rest()[n..].starts_with('(');
                    if interpolated {
                        cur.bump_ascii(n + 1);
                        stack.push(Frame::Interp { parens: 1 });
                    } else {
                        cur.bump_ascii(n);
                        if cur.pos < src.len() {
                            cur.bump();
                        }
                    }
                } else if cur.bump().is_none() {
                    break;
                }
            }
            Some(Frame::Interp { .. }) | None => {
                if cur.starts_with("//") || cur.starts_with("/*") {
                    note_comment(&mut cur, &mut stack, &mut offences, path);
                } else if !open_string(&mut cur, &mut stack) {
                    if let Some(Frame::Interp { parens }) = top {
                        match cur.peek() {
                            Some('(') => {
                                cur.bump();
                                if let Some(Frame::Interp { parens }) = stack.last_mut() {
                                    *parens += 1;
                                }
                            }
                            Some(')') => {
                                cur.bump();
                                if parens == 1 {
                                    stack.pop();
                                } else if let Some(Frame::Interp { parens }) = stack.last_mut() {
                                    *parens -= 1;
                                }
                            }
                            _ => {
                                if cur.bump().is_none() {
                                    break;
                                }
                            }
                        }
                    } else if cur.bump().is_none() {
                        break;
                    }
                }
            }
        }
    }
    offences
}

fn shell_comment_boundary(prev: Option<char>) -> bool {
    match prev {
        None => true,
        Some(c) if c.is_whitespace() => true,
        Some(';' | '&' | '|' | '(' | ')' | '<' | '>') => true,
        _ => false,
    }
}

fn shell_offences(src: &str) -> Vec<Offence> {
    let mut offences = Vec::new();
    let mut line = 1u32;
    let mut col = 1u32;
    let mut chars = src.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;
    let mut escape = false;
    let mut prev: Option<char> = None;
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            line += 1;
            col = 1;
            escape = false;
            prev = Some('\n');
            continue;
        }
        if ch == '\n' {
            line += 1;
            col = 1;
            escape = false;
            prev = Some('\n');
            continue;
        }
        if in_single {
            if ch == '\'' {
                in_single = false;
            }
            prev = Some(ch);
            col += 1;
            continue;
        }
        if in_double {
            if escape {
                escape = false;
                prev = Some(ch);
                col += 1;
                continue;
            }
            if ch == '\\' {
                escape = true;
                prev = Some(ch);
                col += 1;
                continue;
            }
            if ch == '"' {
                in_double = false;
            }
            prev = Some(ch);
            col += 1;
            continue;
        }
        match ch {
            '\'' => {
                in_single = true;
                prev = Some(ch);
                col += 1;
            }
            '"' => {
                in_double = true;
                prev = Some(ch);
                col += 1;
            }
            '#' if shell_comment_boundary(prev) => {
                let shebang = line == 1 && col == 1 && chars.peek() == Some(&'!');
                if !shebang {
                    offences.push(Offence { line, col });
                }
                while let Some(&next) = chars.peek() {
                    if next == '\n' || next == '\r' {
                        break;
                    }
                    chars.next();
                    col += 1;
                }
                prev = Some('#');
            }
            _ => {
                prev = Some(ch);
                col += 1;
            }
        }
    }
    offences
}

fn sql_offences(src: &str) -> Vec<Offence> {
    let mut offences = Vec::new();
    let mut line = 1u32;
    let mut col = 1u32;
    let bytes = src.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch == '\r' {
            i += 1;
            if i < bytes.len() && bytes[i] == b'\n' {
                i += 1;
            }
            line += 1;
            col = 1;
            continue;
        }
        if ch == '\n' {
            i += 1;
            line += 1;
            col = 1;
            continue;
        }
        if ch == '\'' {
            i += 1;
            col += 1;
            while i < bytes.len() {
                if bytes[i] == b'\'' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                        i += 2;
                        col += 2;
                        continue;
                    }
                    i += 1;
                    col += 1;
                    break;
                }
                if bytes[i] == b'\r' {
                    i += 1;
                    if i < bytes.len() && bytes[i] == b'\n' {
                        i += 1;
                    }
                    line += 1;
                    col = 1;
                    continue;
                }
                if bytes[i] == b'\n' {
                    i += 1;
                    line += 1;
                    col = 1;
                    continue;
                }
                i += 1;
                col += 1;
            }
            continue;
        }
        if ch == '-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            offences.push(Offence { line, col });
            i += 2;
            col += 2;
            while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
                col += 1;
            }
            continue;
        }
        if ch == '/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            offences.push(Offence { line, col });
            i += 2;
            col += 2;
            while i + 1 < bytes.len() {
                if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    i += 2;
                    col += 2;
                    break;
                }
                if bytes[i] == b'\r' {
                    i += 1;
                    if i < bytes.len() && bytes[i] == b'\n' {
                        i += 1;
                    }
                    line += 1;
                    col = 1;
                    continue;
                }
                if bytes[i] == b'\n' {
                    i += 1;
                    line += 1;
                    col = 1;
                    continue;
                }
                i += 1;
                col += 1;
            }
            continue;
        }
        i += ch.len_utf8();
        col += 1;
    }
    offences
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|err| io_message(dir, &err))?;
    for entry in entries {
        let entry = entry.map_err(|err| io_message(dir, &err))?;
        let name = entry.file_name();
        let name = name
            .to_str()
            .ok_or_else(|| format!("invalid UTF-8 in path {}", entry.path().display()))?;
        let file_type = entry
            .file_type()
            .map_err(|err| io_message(&entry.path(), &err))?;
        let path = entry.path();
        if file_type.is_dir() {
            if name.starts_with('.') || name == "target" {
                continue;
            }
            collect_files(root, &path, out)?;
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let rel = rel_path(root, &path)?;
        if is_generated(&rel) {
            continue;
        }
        if lang_for_rel(&rel).is_some() {
            out.push((rel, path));
        }
    }
    Ok(())
}

fn rel_path(root: &Path, path: &Path) -> Result<String, String> {
    let rel = path
        .strip_prefix(root)
        .map_err(|_| format!("path {} is outside {}", path.display(), root.display()))?;
    let text = rel
        .to_str()
        .ok_or_else(|| format!("invalid UTF-8 in path {}", path.display()))?;
    Ok(text.replace('\\', "/"))
}

fn io_message(path: &Path, err: &std::io::Error) -> String {
    format!("failed to read {}: {err}", path.display())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::ExitCode;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{comment_offences, format_offence, run, scan_workspace, Lang, Offence};

    fn offences(src: &str, lang: Lang, path: &str) -> Vec<Offence> {
        comment_offences(src, lang, Path::new(path))
    }

    #[test]
    fn rust_strings_and_chars_are_not_comments() {
        for src in [
            r#""https://example.com // still a string""#,
            r##"r#" // not "#"##,
            r###"br##"//"##"###,
            "'/'",
        ] {
            assert_eq!(offences(src, Lang::Rust, "a.rs"), vec![], "{src}");
        }
    }

    #[test]
    fn rust_banned_comments() {
        assert_eq!(
            offences("// banned", Lang::Rust, "a.rs"),
            vec![Offence { line: 1, col: 1 }]
        );
        assert_eq!(
            offences("/* banned */", Lang::Rust, "a.rs"),
            vec![Offence { line: 1, col: 1 }]
        );
        assert_eq!(
            offences("//// not doc", Lang::Rust, "a.rs"),
            vec![Offence { line: 1, col: 1 }]
        );
        assert_eq!(
            offences("/*** not doc */", Lang::Rust, "a.rs"),
            vec![Offence { line: 1, col: 1 }]
        );
        assert_eq!(
            offences("/* outer /* inner */ still */", Lang::Rust, "a.rs"),
            vec![Offence { line: 1, col: 1 }]
        );
        assert_eq!(
            offences("/*", Lang::Rust, "a.rs"),
            vec![Offence { line: 1, col: 1 }]
        );
        assert_eq!(
            offences("/* unterminated\n// still inside", Lang::Rust, "a.rs"),
            vec![Offence { line: 1, col: 1 }]
        );
        assert_eq!(
            offences("/**/ // x", Lang::Rust, "a.rs"),
            vec![Offence { line: 1, col: 1 }, Offence { line: 1, col: 6 }]
        );
        assert_eq!(
            offences("let x = 1; // banned", Lang::Rust, "a.rs"),
            vec![Offence { line: 1, col: 12 }]
        );
        assert_eq!(
            offences("fn main() {\n    // banned\n}\n", Lang::Rust, "a.rs"),
            vec![Offence { line: 2, col: 5 }]
        );
        assert_eq!(
            offences("// a\r\n// b", Lang::Rust, "a.rs"),
            vec![Offence { line: 1, col: 1 }, Offence { line: 2, col: 1 }]
        );
        assert_eq!(
            offences("é//x", Lang::Rust, "a.rs"),
            vec![Offence { line: 1, col: 2 }]
        );
    }

    #[test]
    fn rust_doc_comments_are_allowed() {
        assert_eq!(
            offences("///\n//!\n/** doc */\n/*! doc */", Lang::Rust, "a.rs"),
            vec![]
        );
        assert_eq!(
            offences("/// doc\nlet x = 1; // banned\n", Lang::Rust, "a.rs"),
            vec![Offence { line: 2, col: 12 }]
        );
        assert_eq!(
            offences("/*! doc */ // x", Lang::Rust, "a.rs"),
            vec![Offence { line: 1, col: 12 }]
        );
    }

    #[test]
    fn swift_strings_hide_comments() {
        assert_eq!(
            offences(
                concat!("let _ = \"\"\"\n", "// inside multiline\n", "\"\"\"\n",),
                Lang::Swift,
                "a.swift",
            ),
            vec![]
        );
        assert_eq!(
            offences("let _ = #\"// not\"#\n", Lang::Swift, "a.swift"),
            vec![]
        );
        assert_eq!(
            offences(
                concat!("let _ = #\"\"\"\n", "// not\n", "\"\"\"#\n"),
                Lang::Swift,
                "a.swift",
            ),
            vec![]
        );
        assert_eq!(
            offences("let _ = \"https://example.com\"\n", Lang::Swift, "a.swift"),
            vec![]
        );
        assert_eq!(
            offences("\"hello // \\(1)\"", Lang::Swift, "a.swift"),
            vec![]
        );
    }

    #[test]
    fn swift_interpolation_and_blocks() {
        assert_eq!(
            offences("\"hello \\(1 // banned\n)\"", Lang::Swift, "a.swift"),
            vec![Offence { line: 1, col: 12 }]
        );
        assert_eq!(
            offences("#\"\\#(1 // banned)\"#", Lang::Swift, "a.swift"),
            vec![Offence { line: 1, col: 8 }]
        );
        assert_eq!(
            offences("/* outer /* inner */ still */", Lang::Swift, "a.swift"),
            vec![Offence { line: 1, col: 1 }]
        );
        assert_eq!(
            offences("/* a */ /* b */", Lang::Swift, "a.swift"),
            vec![Offence { line: 1, col: 1 }, Offence { line: 1, col: 9 }]
        );
        assert_eq!(
            offences("/* unterminated\n// still inside", Lang::Swift, "a.swift"),
            vec![Offence { line: 1, col: 1 }]
        );
        assert_eq!(
            offences(
                "/// doc\n//! doc\n/** doc */\n/*! doc */\n",
                Lang::Swift,
                "a.swift"
            ),
            vec![]
        );
        assert_eq!(
            offences("//// not\n/*** not */\n/**/\n", Lang::Swift, "a.swift"),
            vec![
                Offence { line: 1, col: 1 },
                Offence { line: 2, col: 1 },
                Offence { line: 3, col: 1 },
            ]
        );
        assert_eq!(
            offences("// a\r\n// b", Lang::Swift, "a.swift"),
            vec![Offence { line: 1, col: 1 }, Offence { line: 2, col: 1 }]
        );
        assert_eq!(
            offences("é//x", Lang::Swift, "a.swift"),
            vec![Offence { line: 1, col: 2 }]
        );
    }

    #[test]
    fn package_swift_tools_version_is_the_only_allowance() {
        assert_eq!(
            offences(
                "// swift-tools-version: 5.9\n// nope\n",
                Lang::Swift,
                "Package.swift",
            ),
            vec![Offence { line: 2, col: 1 }]
        );
        assert_eq!(
            offences("// swift-tools-version: 5.9", Lang::Swift, "Other.swift"),
            vec![Offence { line: 1, col: 1 }]
        );
        assert_eq!(
            offences(
                " // swift-tools-version: 5.9",
                Lang::Swift,
                "apps/apple/Package.swift",
            ),
            vec![Offence { line: 1, col: 2 }]
        );
        assert_eq!(
            offences(
                "\n// swift-tools-version: 5.9\n",
                Lang::Swift,
                "Package.swift",
            ),
            vec![Offence { line: 2, col: 1 }]
        );
        assert_eq!(
            offences("// swift-tools-version 5.9\n", Lang::Swift, "Package.swift"),
            vec![Offence { line: 1, col: 1 }]
        );
        assert_eq!(
            offences("// SAFETY: reason", Lang::Rust, "src/lib.rs"),
            vec![Offence { line: 1, col: 1 }]
        );
        assert_eq!(
            offences("// SAFETY: reason", Lang::Swift, "Package.swift"),
            vec![Offence { line: 1, col: 1 }]
        );
    }

    #[test]
    fn format_offence_line() {
        assert_eq!(
            format_offence("a.rs", &Offence { line: 2, col: 3 }),
            "a.rs:2:3: comment not allowed; remove it (shell may keep only #! shebang)"
        );
    }

    #[test]
    fn shell_shebang_only_allowance() {
        assert_eq!(
            offences("#!/usr/bin/env bash\necho ok\n", Lang::Shell, "a.sh"),
            vec![]
        );
        assert_eq!(
            offences("#!/usr/bin/env bash\n# banned\n", Lang::Shell, "a.sh"),
            vec![Offence { line: 2, col: 1 }]
        );
        assert_eq!(
            offences("echo ok # banned\n", Lang::Shell, "a.sh"),
            vec![Offence { line: 1, col: 9 }]
        );
        assert_eq!(
            offences("echo \"# not comment\"\n", Lang::Shell, "a.sh"),
            vec![]
        );
        assert_eq!(
            offences("echo '# not comment'\n", Lang::Shell, "a.sh"),
            vec![]
        );
        assert_eq!(
            offences(" # not shebang\n", Lang::Shell, "a.sh"),
            vec![Offence { line: 1, col: 2 }]
        );
        assert_eq!(
            offences("while [[ $# -gt 0 ]]; do :; done\n", Lang::Shell, "a.sh"),
            vec![]
        );
        assert_eq!(
            offences("echo ${#REPO}\n", Lang::Shell, "a.sh"),
            vec![]
        );
        assert_eq!(
            offences("echo foo#notcomment\n", Lang::Shell, "a.sh"),
            vec![]
        );
    }

    #[test]
    fn sql_bans_line_and_block_comments() {
        assert_eq!(
            offences("-- banned\nSELECT 1;\n", Lang::Sql, "a.sql"),
            vec![Offence { line: 1, col: 1 }]
        );
        assert_eq!(
            offences("SELECT 1; -- banned\n", Lang::Sql, "a.sql"),
            vec![Offence { line: 1, col: 11 }]
        );
        assert_eq!(
            offences("SELECT '-- not';\n", Lang::Sql, "a.sql"),
            vec![]
        );
        assert_eq!(
            offences("SELECT '''-- still string';\n", Lang::Sql, "a.sql"),
            vec![]
        );
        assert_eq!(
            offences("/* banned */\nSELECT 1;\n", Lang::Sql, "a.sql"),
            vec![Offence { line: 1, col: 1 }]
        );
    }

    struct Tmp {
        path: std::path::PathBuf,
    }

    impl Tmp {
        fn new(label: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "alting-comments-{}-{}-{}",
                std::process::id(),
                label,
                nanos
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn write_file(root: &Path, rel: &str, body: &[u8]) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }

    #[test]
    fn scan_workspace_filters_paths_and_strings() {
        let tmp = Tmp::new("scan");
        let root = &tmp.path;
        write_file(
            root,
            "a.rs",
            b"\"https://example.com // still a string\"\n// banned\n",
        );
        write_file(root, "apps/apple/Foo.swift", b"// banned\n");
        write_file(root, "apps/apple/Sources/Bar.swift", b"// banned\n");
        write_file(
            root,
            "apps/apple/Sources/AltingFFI/alting_core.swift",
            b"// banned\n",
        );
        write_file(
            root,
            "apps/apple/Sources/AltingFFI/hand.swift",
            b"// banned\n",
        );
        write_file(root, "nested/lib.rs", b"// banned\n");
        write_file(root, "scripts/keep.rs", b"// banned\n");
        write_file(root, "scripts/tool.swift", b"// banned\n");
        write_file(root, "scripts/tool.sh", b"#!/bin/sh\n# banned\n");
        write_file(root, "bin/worktree", b"#!/bin/sh\n# banned\n");
        write_file(root, "crates/server/migrations/0001.sql", b"-- banned\n");
        write_file(root, "target/skip.rs", b"// banned\n");
        write_file(root, "target/nested/skip.rs", b"// banned\n");
        write_file(root, "crates/foo/target/skip.rs", b"// banned\n");
        write_file(root, ".git/skip.rs", b"// banned\n");
        write_file(root, ".hidden/skip.rs", b"// banned\n");
        write_file(root, ".hidden/bad.rs", b"\xff\xfe");
        write_file(root, "apps/other/Other.swift", b"// banned\n");
        write_file(root, "apps/apple.swift", b"// banned\n");
        write_file(root, "Package.swift", b"// swift-tools-version: 5.9\n");
        write_file(
            root,
            "target/AltingFFI/alting_core.swift",
            b"// banned\n",
        );
        let msg = "comment not allowed; remove it (shell may keep only #! shebang)";
        assert_eq!(
            scan_workspace(root).unwrap(),
            vec![
                format!("a.rs:2:1: {msg}"),
                format!("apps/apple.swift:1:1: {msg}"),
                format!("apps/apple/Foo.swift:1:1: {msg}"),
                format!("apps/apple/Sources/AltingFFI/hand.swift:1:1: {msg}"),
                format!("apps/apple/Sources/Bar.swift:1:1: {msg}"),
                format!("apps/other/Other.swift:1:1: {msg}"),
                format!("bin/worktree:2:1: {msg}"),
                format!("crates/server/migrations/0001.sql:1:1: {msg}"),
                format!("nested/lib.rs:1:1: {msg}"),
                format!("scripts/keep.rs:1:1: {msg}"),
                format!("scripts/tool.sh:2:1: {msg}"),
                format!("scripts/tool.swift:1:1: {msg}"),
            ]
        );
    }

    #[test]
    fn scan_workspace_rejects_invalid_utf8() {
        let tmp = Tmp::new("utf8");
        write_file(&tmp.path, "bad.rs", b"\xff\xfe");
        let err = scan_workspace(&tmp.path).unwrap_err();
        assert!(err.contains("invalid UTF-8"), "{err}");
        assert!(err.contains("bad.rs"), "{err}");
    }

    #[test]
    fn run_exit_codes() {
        let clean = Tmp::new("clean");
        write_file(&clean.path, "a.rs", b"fn main() {}\n");
        assert_eq!(run(&clean.path), ExitCode::SUCCESS);

        let dirty = Tmp::new("dirty");
        write_file(&dirty.path, "a.rs", b"// banned\n");
        assert_eq!(run(&dirty.path), ExitCode::from(1));

        let missing = Path::new("/no/such/alting-check-comments-dir");
        assert_eq!(run(missing), ExitCode::FAILURE);
    }
}
