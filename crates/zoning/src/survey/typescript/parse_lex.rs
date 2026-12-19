// Copyright (c) 2026 The Billy Company
//! Zero-dependency TypeScript and JavaScript import lexer.
//!
//! Used when the optional `ts-oxc` feature is disabled, and always compiled so unit
//! tests can verify parity between the built-in scanner and the OXC AST parser.
//!
//! Handles line comments (`//`), block comments (`/* ... */`), single/double quoted
//! strings, template literals (including nested `${...}` expressions), regex literals
//! (with token-before-slash disambiguation and JSX closing tags `</...>`), and extracts:
//! - `import ... from "spec"` / `import "spec"` / `import type ... from "spec"`
//! - `export ... from "spec"` / `export * from "spec"` / `export type ... from "spec"`
//! - `import x = require("spec")`
//! - `import("spec")` (dynamic import and TypeScript `import("spec").T` type queries)
//! - `require("spec")` and `require.resolve("spec")`

use super::parse::{Spec, SpecKind};

#[derive(Clone, Debug, PartialEq, Eq)]
enum TokKind {
    Ident,
    Str(String),
    LParen,
    RParen,
    LBrace,
    RBrace,
    Dot,
    Semi,
    Other(u8),
}

struct Tok {
    kind: TokKind,
    start: usize,
    end: usize,
}

const REGEX_AFTER_WORDS: &[&str] = &[
    "return",
    "typeof",
    "case",
    "do",
    "else",
    "in",
    "of",
    "new",
    "delete",
    "void",
    "throw",
    "instanceof",
    "yield",
    "await",
];

pub(super) fn extract(source: &str) -> Vec<Spec> {
    let tokens = tokenize(source);
    let mut specs = Vec::new();
    let mut i = 0;

    while i < tokens.len() {
        let tok = &tokens[i];
        let text = &source[tok.start..tok.end];

        // Skip property names after `.` (e.g. `obj.import("x")` or `obj.require("x")`).
        let after_dot = i > 0 && tokens[i - 1].kind == TokKind::Dot;
        if after_dot {
            i += 1;
            continue;
        }

        if tok.kind == TokKind::Ident && text == "import" {
            if let Some(next) = tokens.get(i + 1) {
                match &next.kind {
                    // `import "side-effect"`
                    TokKind::Str(s) => {
                        specs.push(Spec {
                            offset: tok.start,
                            specifier: s.clone(),
                            kind: SpecKind::Module,
                        });
                        i += 2;
                        continue;
                    }
                    // `import("spec")` or `type T = import("spec").Foo`
                    TokKind::LParen => {
                        if let Some(Tok { kind: TokKind::Str(s), .. }) = tokens.get(i + 2)
                            && matches!(
                                tokens.get(i + 3).map(|t| &t.kind),
                                Some(TokKind::RParen | TokKind::Other(b','))
                            )
                        {
                            specs.push(Spec {
                                offset: tok.start,
                                specifier: s.clone(),
                                kind: SpecKind::Module,
                            });
                            i += 4;
                            continue;
                        }
                    }
                    // `import ... from "spec"` or `import x = require("spec")`
                    _ => {
                        if let Some((spec, consumed)) = scan_import_stmt(source, &tokens, i) {
                            specs.push(Spec {
                                offset: tok.start,
                                specifier: spec,
                                kind: SpecKind::Module,
                            });
                            i = consumed;
                            continue;
                        }
                    }
                }
            }
        } else if tok.kind == TokKind::Ident && text == "export" {
            if let Some((spec, consumed)) = scan_export_from(source, &tokens, i) {
                specs.push(Spec {
                    offset: tok.start,
                    specifier: spec,
                    kind: SpecKind::Module,
                });
                i = consumed;
                continue;
            }
        } else if tok.kind == TokKind::Ident && text == "require" {
            // `require("spec")` or `require.resolve("spec")`
            if let Some((spec, consumed)) = scan_require(source, &tokens, i) {
                specs.push(Spec {
                    offset: tok.start,
                    specifier: spec,
                    kind: SpecKind::Module,
                });
                i = consumed;
                continue;
            }
        }

        i += 1;
    }

    specs
}

fn scan_import_stmt(source: &str, tokens: &[Tok], start: usize) -> Option<(String, usize)> {
    // Reject `import.meta`
    if matches!(tokens.get(start + 1).map(|t| &t.kind), Some(TokKind::Dot)) {
        return None;
    }
    let mut j = start + 1;
    let mut brace_depth = 0usize;
    while j < tokens.len() {
        let tok = &tokens[j];
        match &tok.kind {
            TokKind::LBrace => brace_depth += 1,
            TokKind::RBrace => brace_depth = brace_depth.saturating_sub(1),
            TokKind::Semi if brace_depth == 0 => return None,
            TokKind::Ident if brace_depth == 0 => {
                let word = &source[tok.start..tok.end];
                if word == "from" {
                    if let Some(Tok { kind: TokKind::Str(s), .. }) = tokens.get(j + 1) {
                        return Some((s.clone(), j + 2));
                    }
                    return None;
                }
                if word == "require"
                    && j >= start + 3
                    && matches!(tokens[j - 1].kind, TokKind::Other(b'='))
                    && let Some((s, next)) = scan_require(source, tokens, j)
                {
                    return Some((s, next));
                }
                // New statement keyword at depth 0 without finding `from`
                if matches!(word, "import" | "export" | "function" | "class" | "const" | "let" | "var")
                    && j > start + 1
                {
                    return None;
                }
            }
            _ => {}
        }
        j += 1;
    }
    None
}

fn scan_export_from(source: &str, tokens: &[Tok], start: usize) -> Option<(String, usize)> {
    let mut j = start + 1;
    // Only `export * ...`, `export { ... } ...`, `export type * ...`, `export type { ... } ...`
    // can have a `from "spec"` clause.
    if matches!(tokens.get(j), Some(t) if t.kind == TokKind::Ident && &source[t.start..t.end] == "type")
    {
        j += 1;
    }
    match tokens.get(j).map(|t| &t.kind) {
        Some(TokKind::Other(b'*')) => {
            j += 1;
            if matches!(tokens.get(j), Some(t) if t.kind == TokKind::Ident && &source[t.start..t.end] == "as")
            {
                j += 2; // skip `as <ident>`
            }
        }
        Some(TokKind::LBrace) => {
            let mut depth = 1usize;
            j += 1;
            while j < tokens.len() && depth > 0 {
                match tokens[j].kind {
                    TokKind::LBrace => depth += 1,
                    TokKind::RBrace => depth -= 1,
                    _ => {}
                }
                j += 1;
            }
        }
        _ => return None,
    }
    if matches!(tokens.get(j), Some(t) if t.kind == TokKind::Ident && &source[t.start..t.end] == "from")
        && let Some(Tok { kind: TokKind::Str(s), .. }) = tokens.get(j + 1)
    {
        return Some((s.clone(), j + 2));
    }
    None
}

fn scan_require(source: &str, tokens: &[Tok], start: usize) -> Option<(String, usize)> {
    let mut j = start + 1;
    if matches!(tokens.get(j).map(|t| &t.kind), Some(TokKind::Dot)) {
        let prop = tokens.get(j + 1)?;
        if prop.kind != TokKind::Ident || &source[prop.start..prop.end] != "resolve" {
            return None;
        }
        j += 2;
    }
    if !matches!(tokens.get(j).map(|t| &t.kind), Some(TokKind::LParen)) {
        return None;
    }
    if let Some(Tok { kind: TokKind::Str(s), .. }) = tokens.get(j + 1)
        && matches!(tokens.get(j + 2).map(|t| &t.kind), Some(TokKind::RParen))
    {
        return Some((s.clone(), j + 3));
    }
    None
}

fn tokenize(source: &str) -> Vec<Tok> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut scanner = Scanner { bytes, source, i: 0, regex_ok: true };
    scanner.scan_until(None, &mut out);
    out
}

struct Scanner<'a> {
    bytes: &'a [u8],
    source: &'a str,
    i: usize,
    regex_ok: bool,
}

impl Scanner<'_> {
    #[allow(clippy::too_many_lines, reason = "single-pass JS/TS token dispatcher")]
    fn scan_until(&mut self, closer: Option<u8>, out: &mut Vec<Tok>) {
        let mut depth = 0usize;
        while self.i < self.bytes.len() {
            let b = self.bytes[self.i];
            if b.is_ascii_whitespace() {
                self.i += 1;
                continue;
            }
            // Comments
            if b == b'/' && self.bytes.get(self.i + 1) == Some(&b'/') {
                self.i += 2;
                while self.i < self.bytes.len() && self.bytes[self.i] != b'\n' {
                    self.i += 1;
                }
                continue;
            }
            if b == b'/' && self.bytes.get(self.i + 1) == Some(&b'*') {
                self.i += 2;
                while self.i + 1 < self.bytes.len()
                    && !(self.bytes[self.i] == b'*' && self.bytes[self.i + 1] == b'/')
                {
                    self.i += 1;
                }
                self.i = (self.i + 2).min(self.bytes.len());
                continue;
            }
            // Hashbang at start of file
            if self.i == 0 && b == b'#' && self.bytes.get(1) == Some(&b'!') {
                while self.i < self.bytes.len() && self.bytes[self.i] != b'\n' {
                    self.i += 1;
                }
                continue;
            }
            // Quoted string
            if b == b'"' || b == b'\'' {
                let start = self.i;
                let val = self.read_quoted(b);
                out.push(Tok { kind: TokKind::Str(val), start, end: self.i });
                self.regex_ok = false;
                continue;
            }
            // Template literal
            if b == b'`' {
                let start = self.i;
                if let Some(plain) = self.read_template(out) {
                    out.push(Tok { kind: TokKind::Str(plain), start, end: self.i });
                }
                self.regex_ok = false;
                continue;
            }
            // Regex literal vs division / JSX closing tag
            if b == b'/' {
                if self.regex_ok && !self.closes_jsx_tag() {
                    self.skip_regex();
                    self.regex_ok = false;
                } else {
                    let start = self.i;
                    self.i += 1;
                    out.push(Tok { kind: TokKind::Other(b'/'), start, end: self.i });
                    self.regex_ok = true;
                }
                continue;
            }
            // Identifier
            if is_ident_start(b) {
                let start = self.i;
                self.i += 1;
                while self.i < self.bytes.len() && is_ident_cont(self.bytes[self.i]) {
                    self.i += 1;
                }
                let word = &self.source[start..self.i];
                out.push(Tok { kind: TokKind::Ident, start, end: self.i });
                self.regex_ok = REGEX_AFTER_WORDS.contains(&word);
                continue;
            }
            // Closer for template `${...}` hole
            if closer == Some(b) && depth == 0 {
                return;
            }
            let start = self.i;
            self.i += 1;
            let kind = match b {
                b'(' => {
                    depth += 1;
                    self.regex_ok = true;
                    TokKind::LParen
                }
                b')' => {
                    depth = depth.saturating_sub(1);
                    self.regex_ok = false;
                    TokKind::RParen
                }
                b'{' => {
                    depth += 1;
                    self.regex_ok = true;
                    TokKind::LBrace
                }
                b'}' => {
                    depth = depth.saturating_sub(1);
                    self.regex_ok = false;
                    TokKind::RBrace
                }
                b'[' => {
                    depth += 1;
                    self.regex_ok = true;
                    TokKind::Other(b)
                }
                b']' => {
                    depth = depth.saturating_sub(1);
                    self.regex_ok = false;
                    TokKind::Other(b)
                }
                b'.' => {
                    self.regex_ok = false;
                    TokKind::Dot
                }
                b';' => {
                    self.regex_ok = true;
                    TokKind::Semi
                }
                _ => {
                    self.regex_ok = b != b'>' || self.bytes.get(start.wrapping_sub(1)) == Some(&b'=');
                    TokKind::Other(b)
                }
            };
            out.push(Tok { kind, start, end: self.i });
        }
    }

    fn read_quoted(&mut self, quote: u8) -> String {
        self.i += 1;
        let mut val = Vec::new();
        while self.i < self.bytes.len() {
            let b = self.bytes[self.i];
            if b == b'\\' && self.i + 1 < self.bytes.len() {
                val.push(self.bytes[self.i + 1]);
                self.i += 2;
                continue;
            }
            self.i += 1;
            if b == quote || b == b'\n' {
                break;
            }
            val.push(b);
        }
        String::from_utf8(val).unwrap_or_default()
    }

    /// Reads a template literal. Returns `Some(text)` if it has no `${...}` interpolations,
    /// otherwise scans any interpolated expressions for nested `import(...)`/`require(...)`.
    fn read_template(&mut self, out: &mut Vec<Tok>) -> Option<String> {
        self.i += 1;
        let mut plain = Vec::new();
        let mut has_holes = false;
        while self.i < self.bytes.len() {
            let b = self.bytes[self.i];
            if b == b'\\' && self.i + 1 < self.bytes.len() {
                if !has_holes {
                    plain.push(self.bytes[self.i + 1]);
                }
                self.i += 2;
                continue;
            }
            if b == b'`' {
                self.i += 1;
                break;
            }
            if b == b'$' && self.bytes.get(self.i + 1) == Some(&b'{') {
                has_holes = true;
                self.i += 2;
                self.regex_ok = true;
                self.scan_until(Some(b'}'), out);
                if self.bytes.get(self.i) == Some(&b'}') {
                    self.i += 1;
                }
                continue;
            }
            if !has_holes {
                plain.push(b);
            }
            self.i += 1;
        }
        (!has_holes).then(|| String::from_utf8(plain).unwrap_or_default())
    }

    fn closes_jsx_tag(&self) -> bool {
        let mut k = self.i;
        while k > 0 && self.bytes[k - 1].is_ascii_whitespace() {
            k -= 1;
        }
        k > 0 && self.bytes[k - 1] == b'<'
    }

    fn skip_regex(&mut self) {
        self.i += 1;
        let mut in_class = false;
        while self.i < self.bytes.len() && self.bytes[self.i] != b'\n' {
            let b = self.bytes[self.i];
            if b == b'\\' && self.i + 1 < self.bytes.len() {
                self.i += 2;
                continue;
            }
            self.i += 1;
            if b == b'[' {
                in_class = true;
            } else if b == b']' {
                in_class = false;
            } else if b == b'/' && !in_class {
                break;
            }
        }
        while self.i < self.bytes.len() && self.bytes[self.i].is_ascii_alphabetic() {
            self.i += 1;
        }
    }
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$' || b >= 0x80
}

fn is_ident_cont(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}
