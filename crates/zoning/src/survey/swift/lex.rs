// Copyright (c) 2026 The Billy Company
//! Swift 6 lexical scanner.
//!
//! Handles nested block comments, single-line and multiline strings, extended raw
//! strings (`#"..."#`), string interpolations (`\(...)` and `\#(...)`), extended
//! and bare regex literals, backtick-escaped identifiers, attributes, and
//! compiler directives. Fails closed on unclosed literals, unclosed comments, and
//! unbalanced delimiters so malformed Swift never silently yields a partial graph.

use crate::Result;

/// One lexical token from a Swift source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Token {
    pub kind: Kind,
    /// Byte offset in the original source.
    pub offset: usize,
    /// Whether this token started on a new line relative to the previous token.
    pub newline: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Kind {
    /// An identifier or keyword. `escaped` is true for backtick identifiers like `` `default` ``.
    Ident {
        text: String,
        escaped: bool,
    },
    /// `@Name` attribute token (stores `Name` without `@`).
    AtIdent(String),
    /// `#name` directive or macro token (stores `name` without `#`).
    HashIdent(String),
    /// A string literal's static text (interpolations are emitted as ordinary tokens).
    StringLit(String),
    /// A numeric or regex literal (ignored for symbol resolution, retained for grammar context).
    Literal,
    /// Single punctuation / delimiter tokens.
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Dot,
    Comma,
    Colon,
    Semicolon,
    Equal,
    Arrow,
    Question,
    Bang,
    LAngle,
    RAngle,
    /// Any other operator token (`+`, `-`, `*`, `/`, `&`, `|`, `...`, `..`, etc.).
    Op(String),
}

/// Tokenize one Swift source file, failing closed on lexical or delimiter errors.
pub(super) fn tokenize(path: &str, source: &str) -> Result<Vec<Token>> {
    let mut lexer = Lexer::new(path, source);
    lexer.lex_all()?;
    lexer.check_delimiters()?;
    Ok(lexer.tokens)
}

#[derive(Clone, Copy)]
struct Delim {
    close: u8,
    offset: usize,
}

struct Lexer<'a> {
    path: &'a str,
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    tokens: Vec<Token>,
    saw_newline: bool,
    delims: Vec<Delim>,
}

impl<'a> Lexer<'a> {
    fn new(path: &'a str, src: &'a str) -> Self {
        Self {
            path,
            src,
            bytes: src.as_bytes(),
            pos: 0,
            tokens: Vec::new(),
            saw_newline: true,
            delims: Vec::new(),
        }
    }

    fn line_at(&self, offset: usize) -> usize {
        self.src[..offset.min(self.src.len())].matches('\n').count() + 1
    }

    fn err(&self, offset: usize, message: impl std::fmt::Display) -> crate::Error {
        format!("{}:{}: {message}", self.path, self.line_at(offset)).into()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, delta: usize) -> Option<u8> {
        self.bytes.get(self.pos + delta).copied()
    }

    fn emit(&mut self, kind: Kind, offset: usize) {
        let newline = self.saw_newline;
        self.saw_newline = false;
        self.tokens.push(Token { kind, offset, newline });
    }

    fn lex_all(&mut self) -> Result<()> {
        while self.pos < self.bytes.len() {
            if !self.step(None)? {
                break;
            }
        }
        Ok(())
    }

    /// Lex one token. If `stop_rparen_depth` is `Some(d)`, returns `Ok(false)` when a
    /// closing `)` brings `self.delims.len()` back to `d` (closing a string interpolation).
    fn step(&mut self, stop_rparen_depth: Option<usize>) -> Result<bool> {
        self.skip_ws_and_comments()?;
        if self.pos >= self.bytes.len() {
            return Ok(false);
        }

        let start = self.pos;
        let b = self.bytes[self.pos];

        // Extended raw string `#"..."#` or extended regex `#/.../#`.
        if b == b'#' {
            let hashes = self.count_hashes(start);
            match self.peek_at(hashes) {
                Some(b'"') => {
                    self.pos += hashes;
                    self.lex_string(start, hashes)?;
                    return Ok(true);
                }
                Some(b'/') => {
                    self.pos += hashes;
                    self.lex_extended_regex(start, hashes)?;
                    return Ok(true);
                }
                _ => {
                    self.pos += 1;
                    if let Some(name) = self.read_ident_str() {
                        self.emit(Kind::HashIdent(name), start);
                    } else {
                        self.emit(Kind::Op("#".to_owned()), start);
                    }
                    return Ok(true);
                }
            }
        }

        if b == b'"' {
            self.lex_string(start, 0)?;
            return Ok(true);
        }

        if b == b'/' && self.can_start_bare_regex() && self.try_lex_bare_regex(start) {
            return Ok(true);
        }

        if b == b'@' {
            self.pos += 1;
            if let Some(name) = self.read_ident_str() {
                self.emit(Kind::AtIdent(name), start);
            } else {
                self.emit(Kind::Op("@".to_owned()), start);
            }
            return Ok(true);
        }

        if b == b'`' {
            self.lex_backtick_ident(start)?;
            return Ok(true);
        }

        if b.is_ascii_digit() {
            self.lex_number(start);
            return Ok(true);
        }

        if b == b'$' {
            self.pos += 1;
            while self.pos < self.bytes.len()
                && (self.bytes[self.pos].is_ascii_alphanumeric() || self.bytes[self.pos] == b'_')
            {
                self.pos += 1;
            }
            self.emit(
                Kind::Ident { text: self.src[start..self.pos].to_owned(), escaped: false },
                start,
            );
            return Ok(true);
        }

        if let Some(ch) = self.src[self.pos..].chars().next()
            && is_ident_start(ch)
            && let Some(name) = self.read_ident_str()
        {
            self.emit(Kind::Ident { text: name, escaped: false }, start);
            return Ok(true);
        }

        self.lex_punct_or_op(b, start, stop_rparen_depth)
    }

    fn lex_punct_or_op(
        &mut self,
        b: u8,
        start: usize,
        stop_rparen_depth: Option<usize>,
    ) -> Result<bool> {
        match b {
            b'(' => {
                self.pos += 1;
                self.delims.push(Delim { close: b')', offset: start });
                self.emit(Kind::LParen, start);
            }
            b')' => {
                self.pos += 1;
                if stop_rparen_depth.is_some_and(|d| self.delims.len() == d) {
                    return Ok(false);
                }
                self.pop_delim(b')', start)?;
                self.emit(Kind::RParen, start);
            }
            b'{' => {
                self.pos += 1;
                self.delims.push(Delim { close: b'}', offset: start });
                self.emit(Kind::LBrace, start);
            }
            b'}' => {
                self.pos += 1;
                self.pop_delim(b'}', start)?;
                self.emit(Kind::RBrace, start);
            }
            b'[' => {
                self.pos += 1;
                self.delims.push(Delim { close: b']', offset: start });
                self.emit(Kind::LBracket, start);
            }
            b']' => {
                self.pos += 1;
                self.pop_delim(b']', start)?;
                self.emit(Kind::RBracket, start);
            }
            b'.' => {
                if self.peek_at(1) == Some(b'.') {
                    self.pos += if self.peek_at(2) == Some(b'.') || self.peek_at(2) == Some(b'<') {
                        3
                    } else {
                        2
                    };
                    self.emit(Kind::Op(self.src[start..self.pos].to_owned()), start);
                } else {
                    self.pos += 1;
                    self.emit(Kind::Dot, start);
                }
            }
            b',' => {
                self.pos += 1;
                self.emit(Kind::Comma, start);
            }
            b':' => {
                self.pos += 1;
                self.emit(Kind::Colon, start);
            }
            b';' => {
                self.pos += 1;
                self.emit(Kind::Semicolon, start);
            }
            b'-' if self.peek_at(1) == Some(b'>') => {
                self.pos += 2;
                self.emit(Kind::Arrow, start);
            }
            b'=' if !matches!(self.peek_at(1), Some(b'=')) => {
                self.pos += 1;
                self.emit(Kind::Equal, start);
            }
            b'?' if !matches!(self.peek_at(1), Some(b'?')) => {
                self.pos += 1;
                self.emit(Kind::Question, start);
            }
            b'!' if !matches!(self.peek_at(1), Some(b'=')) => {
                self.pos += 1;
                self.emit(Kind::Bang, start);
            }
            b'<' if !is_operator_cont(self.peek_at(1)) => {
                self.pos += 1;
                self.emit(Kind::LAngle, start);
            }
            b'>' if !is_operator_cont(self.peek_at(1)) => {
                self.pos += 1;
                self.emit(Kind::RAngle, start);
            }
            _ => {
                let ch = self.src[self.pos..].chars().next().map_or(1, char::len_utf8);
                self.pos += ch;
                while self.pos < self.bytes.len() && is_operator_byte(self.bytes[self.pos]) {
                    // Stop before `//` or `/*` comments.
                    if self.bytes[self.pos] == b'/' && matches!(self.peek_at(1), Some(b'/' | b'*'))
                    {
                        break;
                    }
                    self.pos += 1;
                }
                self.emit(Kind::Op(self.src[start..self.pos].to_owned()), start);
            }
        }
        Ok(true)
    }

    fn pop_delim(&mut self, close: u8, offset: usize) -> Result<()> {
        match self.delims.pop() {
            Some(open) if open.close == close => Ok(()),
            Some(open) => Err(self.err(
                offset,
                format!(
                    "unbalanced `{}` (expected `{}` to match line {})",
                    close as char,
                    open.close as char,
                    self.line_at(open.offset)
                ),
            )),
            None => Err(self.err(offset, format!("unexpected closing `{}`", close as char))),
        }
    }

    fn check_delimiters(&self) -> Result<()> {
        if let Some(open) = self.delims.last() {
            return Err(self.err(
                open.offset,
                format!("unclosed delimiter (expected `{}`)", open.close as char),
            ));
        }
        Ok(())
    }

    fn skip_ws_and_comments(&mut self) -> Result<()> {
        loop {
            while self.pos < self.bytes.len() {
                match self.bytes[self.pos] {
                    b' ' | b'\t' | b'\r' | 0x0b | 0x0c => self.pos += 1,
                    b'\n' => {
                        self.saw_newline = true;
                        self.pos += 1;
                    }
                    _ => break,
                }
            }
            if self.pos + 1 < self.bytes.len()
                && self.bytes[self.pos] == b'/'
                && self.bytes[self.pos + 1] == b'/'
            {
                self.pos += 2;
                while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                    self.pos += 1;
                }
                continue;
            }
            if self.pos + 1 < self.bytes.len()
                && self.bytes[self.pos] == b'/'
                && self.bytes[self.pos + 1] == b'*'
            {
                let comment_start = self.pos;
                self.pos += 2;
                let mut depth = 1usize;
                while self.pos < self.bytes.len() && depth > 0 {
                    if self.pos + 1 < self.bytes.len()
                        && self.bytes[self.pos] == b'/'
                        && self.bytes[self.pos + 1] == b'*'
                    {
                        depth += 1;
                        self.pos += 2;
                    } else if self.pos + 1 < self.bytes.len()
                        && self.bytes[self.pos] == b'*'
                        && self.bytes[self.pos + 1] == b'/'
                    {
                        depth -= 1;
                        self.pos += 2;
                    } else {
                        if self.bytes[self.pos] == b'\n' {
                            self.saw_newline = true;
                        }
                        self.pos += 1;
                    }
                }
                if depth > 0 {
                    return Err(self.err(comment_start, "unclosed block comment"));
                }
                continue;
            }
            break;
        }
        Ok(())
    }

    fn count_hashes(&self, from: usize) -> usize {
        self.bytes[from..].iter().take_while(|&&b| b == b'#').count()
    }

    fn lex_string(&mut self, start: usize, hashes: usize) -> Result<()> {
        let multiline = self.peek() == Some(b'"')
            && self.peek_at(1) == Some(b'"')
            && self.peek_at(2) == Some(b'"');
        self.pos += if multiline { 3 } else { 1 };

        let mut value = String::new();
        let mut had_interpolation = false;

        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if !multiline && b == b'\n' {
                return Err(self.err(start, "unclosed string literal"));
            }
            // Check closing delimiter.
            if multiline
                && b == b'"'
                && self.peek_at(1) == Some(b'"')
                && self.peek_at(2) == Some(b'"')
                && self.count_hashes(self.pos + 3) >= hashes
            {
                self.pos += 3 + hashes;
                if had_interpolation {
                    self.emit(Kind::Literal, start);
                } else {
                    self.emit(Kind::StringLit(value), start);
                }
                return Ok(());
            }
            if !multiline && b == b'"' && self.count_hashes(self.pos + 1) >= hashes {
                self.pos += 1 + hashes;
                if had_interpolation {
                    self.emit(Kind::Literal, start);
                } else {
                    self.emit(Kind::StringLit(value), start);
                }
                return Ok(());
            }

            // Escape sequence or interpolation: `\` followed by `hashes` `#`s.
            if b == b'\\' && self.count_hashes(self.pos + 1) >= hashes {
                let after = self.pos + 1 + hashes;
                if self.bytes.get(after) == Some(&b'(') {
                    had_interpolation = true;
                    let interp_start = after;
                    self.pos = after + 1;
                    // Wrap interpolation tokens in synthetic parens so expression context stays clear.
                    let saved_depth = self.delims.len();
                    self.emit(Kind::LParen, interp_start);
                    let mut closed = false;
                    while self.pos < self.bytes.len() {
                        if !self.step(Some(saved_depth))? {
                            closed = true;
                            break;
                        }
                    }
                    if !closed {
                        return Err(self.err(interp_start, "unclosed string interpolation"));
                    }
                    self.emit(Kind::RParen, self.pos.saturating_sub(1));
                    continue;
                }
                // Ordinary escape inside string literal.
                if after < self.bytes.len() {
                    let esc = self.bytes[after];
                    match esc {
                        b'n' => value.push('\n'),
                        b'r' => value.push('\r'),
                        b't' => value.push('\t'),
                        b'\\' => value.push('\\'),
                        b'"' => value.push('"'),
                        b'\'' => value.push('\''),
                        other => value.push(other as char),
                    }
                    self.pos = after + 1;
                    continue;
                }
            }

            if let Some(ch) = self.src[self.pos..].chars().next() {
                value.push(ch);
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        Err(self.err(start, "unclosed string literal"))
    }

    fn lex_extended_regex(&mut self, start: usize, hashes: usize) -> Result<()> {
        // Consume leading `/`.
        self.pos += 1;
        while self.pos < self.bytes.len() {
            if self.bytes[self.pos] == b'/' && self.count_hashes(self.pos + 1) >= hashes {
                self.pos += 1 + hashes;
                self.emit(Kind::Literal, start);
                return Ok(());
            }
            self.pos += 1;
        }
        Err(self.err(start, "unclosed extended regex literal"))
    }

    fn can_start_bare_regex(&self) -> bool {
        // Cannot be `//`, `/*`, or `/ ` (leading space is forbidden in bare Swift regex literals).
        if matches!(self.peek_at(1), None | Some(b'/' | b'*' | b' ' | b'\t' | b'\n' | b'\r')) {
            return false;
        }
        match self.tokens.last().map(|t| &t.kind) {
            None
            | Some(
                Kind::LParen
                | Kind::LBracket
                | Kind::LBrace
                | Kind::Comma
                | Kind::Semicolon
                | Kind::Colon
                | Kind::Equal
                | Kind::Arrow
                | Kind::Question
                | Kind::Op(_),
            ) => true,
            Some(Kind::Ident { text, escaped: false }) => {
                matches!(
                    text.as_str(),
                    "return" | "throw" | "case" | "in" | "where" | "try" | "await"
                )
            }
            _ => false,
        }
    }

    fn try_lex_bare_regex(&mut self, start: usize) -> bool {
        let mut i = self.pos + 1;
        let mut in_class = false;
        while i < self.bytes.len() {
            match self.bytes[i] {
                b'\n' | b'\r' => return false,
                b'\\' => i += 2,
                b'[' => {
                    in_class = true;
                    i += 1;
                }
                b']' => {
                    in_class = false;
                    i += 1;
                }
                b'/' if !in_class => {
                    self.pos = i + 1;
                    self.emit(Kind::Literal, start);
                    return true;
                }
                _ => i += 1,
            }
        }
        false
    }

    fn lex_backtick_ident(&mut self, start: usize) -> Result<()> {
        self.pos += 1;
        let inner_start = self.pos;
        while self.pos < self.bytes.len()
            && self.bytes[self.pos] != b'`'
            && self.bytes[self.pos] != b'\n'
        {
            self.pos += 1;
        }
        if self.peek() != Some(b'`') || self.pos == inner_start {
            return Err(self.err(start, "unclosed backtick identifier"));
        }
        let text = self.src[inner_start..self.pos].to_owned();
        self.pos += 1;
        self.emit(Kind::Ident { text, escaped: true }, start);
        Ok(())
    }

    fn lex_number(&mut self, start: usize) {
        self.pos += 1;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            let keep = b.is_ascii_alphanumeric()
                || b == b'_'
                || (b == b'.' && self.peek_at(1).is_some_and(|n| n.is_ascii_digit()))
                || (matches!(b, b'+' | b'-')
                    && self.pos > start
                    && matches!(self.bytes[self.pos - 1], b'e' | b'E' | b'p' | b'P'));
            if keep {
                self.pos += 1;
            } else {
                break;
            }
        }
        self.emit(Kind::Literal, start);
    }

    fn read_ident_str(&mut self) -> Option<String> {
        let start = self.pos;
        let mut chars = self.src[self.pos..].chars();
        let first = chars.next()?;
        if !is_ident_start(first) {
            return None;
        }
        self.pos += first.len_utf8();
        for ch in chars {
            if is_ident_continue(ch) {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        Some(self.src[start..self.pos].to_owned())
    }
}

fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_alphabetic()
}

fn is_ident_continue(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

fn is_operator_byte(b: u8) -> bool {
    matches!(
        b,
        b'+' | b'-'
            | b'*'
            | b'/'
            | b'%'
            | b'='
            | b'!'
            | b'<'
            | b'>'
            | b'&'
            | b'|'
            | b'^'
            | b'~'
            | b'?'
    )
}

fn is_operator_cont(b: Option<u8>) -> bool {
    b.is_some_and(|c| matches!(c, b'=' | b'<' | b'>' | b'-' | b'+'))
}
