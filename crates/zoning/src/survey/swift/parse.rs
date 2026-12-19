// Copyright (c) 2026 The Billy Company
//! Swift source extraction: `import` declarations, top-level module-visible
//! declarations, and lexically scoped symbol references.
//!
//! Within one Swift module, files share a flat namespace without intra-module
//! `import` statements. Extracting top-level non-private declarations in pass 1
//! and resolving unshadowed identifier references in pass 2 yields the real
//! file-to-file dependency graph that `zones`, `seal`, `keep`, and `cycle` judge.

use std::collections::HashSet;

use super::lex::{Kind, Token, tokenize};
use crate::Result;

/// One `import` declaration extracted from a Swift source file.
#[derive(Debug, Clone)]
pub(super) struct ImportDecl {
    /// Root module name (`IOKit` for `import IOKit.ps`).
    pub module: String,
    /// Full module path as written (`IOKit.ps` or `Foundation`).
    pub spec: String,
    /// Byte offset of the `import` keyword in the original source.
    pub offset: usize,
}

/// One intra-module symbol reference resolved to a candidate top-level name.
#[derive(Debug, Clone)]
pub(super) struct SymbolRef {
    pub name: String,
    pub offset: usize,
}

/// Parsed single Swift file, ready for cross-file resolution within its target.
pub(super) struct ParsedFile {
    pub imports: Vec<ImportDecl>,
    /// Top-level symbols visible to other files in the same module.
    pub exports: Vec<String>,
    /// Top-level `private`/`fileprivate` symbols visible only inside this file.
    pub file_privates: Vec<String>,
    tokens: Vec<Token>,
}

/// Tokenize and extract imports and top-level declarations for one Swift file.
#[allow(clippy::too_many_lines)]
pub(super) fn parse_file(path: &str, source: &str) -> Result<ParsedFile> {
    let tokens = tokenize(path, source)?;
    let mut imports = Vec::new();
    let mut exports = Vec::new();
    let mut file_privates = Vec::new();

    let mut i = 0usize;
    let mut brace_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut is_file_private = false;

    while i < tokens.len() {
        match &tokens[i].kind {
            Kind::LBrace => {
                brace_depth += 1;
                is_file_private = false;
                i += 1;
                continue;
            }
            Kind::RBrace => {
                brace_depth = brace_depth.saturating_sub(1);
                is_file_private = false;
                i += 1;
                continue;
            }
            Kind::LParen => {
                paren_depth += 1;
                i += 1;
                continue;
            }
            Kind::RParen => {
                paren_depth = paren_depth.saturating_sub(1);
                i += 1;
                continue;
            }
            Kind::LBracket => {
                bracket_depth += 1;
                i += 1;
                continue;
            }
            Kind::RBracket => {
                bracket_depth = bracket_depth.saturating_sub(1);
                i += 1;
                continue;
            }
            Kind::Semicolon => {
                is_file_private = false;
                i += 1;
                continue;
            }
            _ => {}
        }

        if brace_depth > 0 || paren_depth > 0 || bracket_depth > 0 {
            i += 1;
            continue;
        }

        // Reset modifier state at the start of a new top-level line unless the previous
        // token was a modifier or attribute continuing onto this line.
        if tokens[i].newline && !prev_continues_decl(&tokens, i) {
            is_file_private = false;
        }

        match &tokens[i].kind {
            Kind::Ident { text, escaped: false } => match text.as_str() {
                "private" | "fileprivate" => {
                    // `private(set)` / `fileprivate(set)` restricts only the setter; the
                    // declaration itself remains module-visible (internal).
                    if matches!(tokens.get(i + 1).map(|t| &t.kind), Some(Kind::LParen)) {
                        if let Some(end) =
                            skip_balanced(&tokens, i + 1, &Kind::LParen, &Kind::RParen)
                        {
                            i = end + 1;
                            continue;
                        }
                    } else {
                        is_file_private = true;
                    }
                    i += 1;
                }
                "public" | "open" | "internal" | "package" => {
                    if matches!(tokens.get(i + 1).map(|t| &t.kind), Some(Kind::LParen)) {
                        if let Some(end) =
                            skip_balanced(&tokens, i + 1, &Kind::LParen, &Kind::RParen)
                        {
                            i = end + 1;
                            continue;
                        }
                    } else {
                        is_file_private = false;
                    }
                    i += 1;
                }
                "import" if !prev_is_dot(&tokens, i) => {
                    let offset = tokens[i].offset;
                    if let Some((decl, next_i)) = parse_import(&tokens, i, offset) {
                        imports.push(decl);
                        i = next_i;
                    } else {
                        i += 1;
                    }
                    is_file_private = false;
                }
                "struct" | "class" | "actor" | "enum" | "protocol" | "typealias"
                | "precedencegroup" | "macro"
                    if !prev_is_dot(&tokens, i) =>
                {
                    if let Some(Kind::Ident { text: name, .. }) =
                        tokens.get(i + 1).map(|t| &t.kind)
                    {
                        record_decl(name, is_file_private, &mut exports, &mut file_privates);
                    }
                    is_file_private = false;
                    i += 1;
                }
                "func" if !prev_is_dot(&tokens, i) => {
                    // Only named functions (skip operator functions like `func ==`).
                    if let Some(Kind::Ident { text: name, .. }) =
                        tokens.get(i + 1).map(|t| &t.kind)
                    {
                        record_decl(name, is_file_private, &mut exports, &mut file_privates);
                    }
                    is_file_private = false;
                    i += 1;
                }
                "let" | "var" if !prev_is_dot(&tokens, i) => {
                    let mut names = Vec::new();
                    let next_i = collect_binding_names(&tokens, i + 1, &mut names);
                    for name in names {
                        record_decl(&name, is_file_private, &mut exports, &mut file_privates);
                    }
                    is_file_private = false;
                    i = next_i;
                }
                "extension" => {
                    is_file_private = false;
                    i += 1;
                }
                _ => {
                    i += 1;
                }
            },
            Kind::AtIdent(_) => {
                // Skip `@Attribute(...)` arguments without clearing `is_file_private`.
                if matches!(tokens.get(i + 1).map(|t| &t.kind), Some(Kind::LParen))
                    && let Some(end) = skip_balanced(&tokens, i + 1, &Kind::LParen, &Kind::RParen)
                {
                    i = end + 1;
                    continue;
                }
                i += 1;
            }
            Kind::HashIdent(dir) if matches!(dir.as_str(), "if" | "elseif" | "else" | "endif") => {
                // Compiler control statements sit at top level; declarations inside both
                // branches are collected (conservative union, matching Rust `#[cfg]`).
                is_file_private = false;
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }

    Ok(ParsedFile { imports, exports, file_privates, tokens })
}

/// Extract unshadowed symbol references from `parsed` that match `known_symbols`.
pub(super) fn extract_references(
    parsed: &ParsedFile,
    known_symbols: &HashSet<&str>,
    current_module: Option<&str>,
) -> Vec<SymbolRef> {
    if known_symbols.is_empty() {
        return Vec::new();
    }

    let mut file_scope: HashSet<String> = HashSet::new();
    for name in &parsed.file_privates {
        file_scope.insert(name.clone());
    }
    for name in &parsed.exports {
        file_scope.insert(name.clone());
    }

    let mut walker = RefWalker {
        tokens: &parsed.tokens,
        known: known_symbols,
        current_module,
        scopes: vec![file_scope],
        refs: Vec::new(),
    };
    walker.walk_range(0, parsed.tokens.len());
    walker.refs
}

struct RefWalker<'a> {
    tokens: &'a [Token],
    known: &'a HashSet<&'a str>,
    current_module: Option<&'a str>,
    scopes: Vec<HashSet<String>>,
    refs: Vec<SymbolRef>,
}

impl RefWalker<'_> {
    fn is_shadowed(&self, name: &str) -> bool {
        self.scopes.iter().rev().any(|scope| scope.contains(name))
    }

    fn bind_current(&mut self, name: String) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name);
        }
    }

    fn record_if_known(&mut self, name: &str, offset: usize) {
        if self.known.contains(name) && !self.is_shadowed(name) {
            self.refs.push(SymbolRef { name: name.to_owned(), offset });
        }
    }

    #[allow(clippy::too_many_lines)]
    fn walk_range(&mut self, start: usize, end: usize) {
        let mut i = start;
        while i < end {
            match &self.tokens[i].kind {
                Kind::LBrace => {
                    if let Some(close) =
                        skip_balanced_within(self.tokens, i, end, &Kind::LBrace, &Kind::RBrace)
                    {
                        let mut scope = HashSet::new();
                        // If this brace opens a type or extension body, pre-scan depth-1 member
                        // declarations so forward references to methods/properties shadow globals.
                        if opens_type_body(self.tokens, start, i) {
                            prescan_type_members(self.tokens, i + 1, close, &mut scope);
                        } else {
                            // Check for closure parameter list `{ a, b in ... }`.
                            let after_params =
                                self.collect_closure_header(i + 1, close, &mut scope);
                            self.scopes.push(scope);
                            self.walk_range(after_params, close);
                            self.scopes.pop();
                            i = close + 1;
                            continue;
                        }
                        self.scopes.push(scope);
                        self.walk_range(i + 1, close);
                        self.scopes.pop();
                        i = close + 1;
                        continue;
                    }
                    i += 1;
                }
                Kind::AtIdent(attr) => {
                    // Property wrappers (`@MyWrapper`) and result builders (`@MyBuilder`)
                    // reference top-level types declared in the module.
                    self.record_if_known(attr, self.tokens[i].offset);
                    i += 1;
                }
                Kind::HashIdent(name) => {
                    // Freestanding macro invocations (`#myMacro(...)`).
                    if !is_compiler_directive(name) {
                        self.record_if_known(name, self.tokens[i].offset);
                    }
                    i += 1;
                }
                Kind::Ident { text, escaped: false } => {
                    if prev_is_dot(self.tokens, i) {
                        i += 1;
                        continue;
                    }
                    match text.as_str() {
                        "import" => {
                            // Skip import path tokens (`import Module.Submodule`).
                            if let Some((_, next_i)) =
                                parse_import(self.tokens, i, self.tokens[i].offset)
                            {
                                i = next_i.min(end);
                                continue;
                            }
                            i += 1;
                        }
                        "struct" | "class" | "actor" | "enum" | "protocol" | "typealias"
                        | "associatedtype" | "precedencegroup" | "macro" => {
                            // Skip the declared type name itself; walk generics/inheritance/body.
                            i += 1;
                            if i < end && matches!(self.tokens[i].kind, Kind::Ident { .. }) {
                                i += 1;
                            }
                            if i < end && self.tokens[i].kind == Kind::LAngle {
                                i = self.walk_generic_params(i, end);
                            }
                        }
                        "func" => {
                            i += 1;
                            // Skip the function name itself.
                            if i < end && matches!(self.tokens[i].kind, Kind::Ident { .. }) {
                                i += 1;
                            }
                            let mut fn_scope = HashSet::new();
                            if i < end && self.tokens[i].kind == Kind::LAngle {
                                i = self.collect_generic_params_into(i, end, &mut fn_scope);
                            }
                            if i < end && self.tokens[i].kind == Kind::LParen {
                                i = self.walk_fn_params(i, end, &mut fn_scope);
                            }
                            // Walk return type / throws / where clause until `{` or end of decl.
                            let body_open = find_decl_body_brace(self.tokens, i, end);
                            self.scopes.push(fn_scope);
                            if let Some(open) = body_open
                                && let Some(close) = skip_balanced_within(
                                    self.tokens,
                                    open,
                                    end,
                                    &Kind::LBrace,
                                    &Kind::RBrace,
                                )
                            {
                                self.walk_range(i, open);
                                self.walk_range(open + 1, close);
                                self.scopes.pop();
                                i = close + 1;
                                continue;
                            }
                            self.scopes.pop();
                        }
                        "init" | "subscript" => {
                            i += 1;
                            if i < end
                                && matches!(self.tokens[i].kind, Kind::Question | Kind::Bang)
                            {
                                i += 1;
                            }
                            let mut fn_scope = HashSet::new();
                            if i < end && self.tokens[i].kind == Kind::LAngle {
                                i = self.collect_generic_params_into(i, end, &mut fn_scope);
                            }
                            if i < end && self.tokens[i].kind == Kind::LParen {
                                i = self.walk_fn_params(i, end, &mut fn_scope);
                            }
                            let body_open = find_decl_body_brace(self.tokens, i, end);
                            self.scopes.push(fn_scope);
                            if let Some(open) = body_open
                                && let Some(close) = skip_balanced_within(
                                    self.tokens,
                                    open,
                                    end,
                                    &Kind::LBrace,
                                    &Kind::RBrace,
                                )
                            {
                                self.walk_range(i, open);
                                self.walk_range(open + 1, close);
                                self.scopes.pop();
                                i = close + 1;
                                continue;
                            }
                            self.scopes.pop();
                        }
                        "let" | "var" => {
                            let mut names = Vec::new();
                            let after_pat = collect_local_pattern(self.tokens, i + 1, end, &mut names);
                            // Bind after walking type annotation & initializer? For simplicity and
                            // accuracy on `let x: MyType = MyType()`, walk from `after_pat` and
                            // bind immediately if not at file scope (file scope already has top-levels).
                            if self.scopes.len() > 1 {
                                for name in names {
                                    self.bind_current(name);
                                }
                            }
                            i = after_pat;
                        }
                        "for" => {
                            i += 1;
                            // `for case let x in ...` or `for x in ...` or `for (a, b) in ...`.
                            let mut names = Vec::new();
                            while i < end {
                                if matches!(
                                    &self.tokens[i].kind,
                                    Kind::Ident { text, escaped: false } if text == "in"
                                ) {
                                    i += 1;
                                    break;
                                }
                                if let Kind::Ident { text, escaped } = &self.tokens[i].kind
                                    && (*escaped || !is_keyword(text))
                                    && text != "_"
                                {
                                    names.push(text.clone());
                                }
                                i += 1;
                            }
                            if self.scopes.len() > 1 {
                                for name in names {
                                    self.bind_current(name);
                                }
                            }
                        }
                        "case" => {
                            // Inside an enum body, `case foo(MyType)` declares `foo`, whereas
                            // inside a `switch`, `case let x as MyType:` binds `x` and refs `MyType`.
                            // Skip only bare `case ident` when followed by `(` or `,` or newline or `=`.
                            i += 1;
                            if i < end
                                && let Kind::Ident { text: case_name, escaped: false } =
                                    &self.tokens[i].kind
                                && !is_keyword(case_name)
                                && !matches!(
                                    self.tokens.get(i + 1).map(|t| &t.kind),
                                    Some(Kind::Dot | Kind::Colon)
                                )
                            {
                                // Likely an enum case name declaration; skip it, walk associated types.
                                i += 1;
                            }
                        }
                        kw if is_keyword(kw) => {
                            i += 1;
                        }
                        _ => {
                            self.visit_ident(i, text, end);
                            i += 1;
                        }
                    }
                }
                Kind::Ident { text, escaped: true } => {
                    if !prev_is_dot(self.tokens, i) {
                        self.visit_ident(i, text, end);
                    }
                    i += 1;
                }
                _ => {
                    i += 1;
                }
            }
        }
    }

    fn visit_ident(&mut self, i: usize, text: &str, end: usize) {
        // Skip argument labels / dictionary or tuple labels (`label: expr`).
        // Ternary `cond ? TrueIdent : FalseIdent` has `?` immediately before `TrueIdent`,
        // so `TrueIdent` is a value reference, not a label.
        if i + 1 < end
            && self.tokens[i + 1].kind == Kind::Colon
            && !matches!(self.tokens.get(i.wrapping_sub(1)).map(|t| &t.kind), Some(Kind::Question))
        {
            return;
        }

        // Explicit module qualification: `CurrentModule.TopLevelSymbol`.
        if self.current_module == Some(text)
            && i + 2 < end
            && self.tokens[i + 1].kind == Kind::Dot
            && let Kind::Ident { text: member, .. } = &self.tokens[i + 2].kind
        {
            if self.known.contains(member.as_str()) {
                self.refs.push(SymbolRef {
                    name: member.clone(),
                    offset: self.tokens[i + 2].offset,
                });
            }
            return;
        }

        self.record_if_known(text, self.tokens[i].offset);
    }

    fn walk_generic_params(&mut self, open: usize, end: usize) -> usize {
        let mut dummy = HashSet::new();
        self.collect_generic_params_into(open, end, &mut dummy)
    }

    fn collect_generic_params_into(
        &mut self,
        open: usize,
        end: usize,
        out_scope: &mut HashSet<String>,
    ) -> usize {
        let Some(close) = find_angle_close(self.tokens, open, end) else {
            return open + 1;
        };
        let mut i = open + 1;
        let mut expect_param = true;
        while i < close {
            match &self.tokens[i].kind {
                Kind::Ident { text, .. } if expect_param => {
                    out_scope.insert(text.clone());
                    expect_param = false;
                    i += 1;
                }
                Kind::Colon => {
                    // Constraint type(s) follow until `,` at depth 0.
                    i += 1;
                    let start_c = i;
                    let mut depth = 0usize;
                    while i < close {
                        match self.tokens[i].kind {
                            Kind::LAngle | Kind::LParen | Kind::LBracket => depth += 1,
                            Kind::RAngle | Kind::RParen | Kind::RBracket => {
                                depth = depth.saturating_sub(1);
                            }
                            Kind::Comma if depth == 0 => break,
                            _ => {}
                        }
                        i += 1;
                    }
                    self.walk_range(start_c, i);
                }
                Kind::Comma => {
                    expect_param = true;
                    i += 1;
                }
                _ => i += 1,
            }
        }
        close + 1
    }

    /// Walk a `func`/`init`/`subscript` parameter list `(...)`, binding internal parameter
    /// names into `fn_scope` while visiting all parameter types and default value expressions.
    fn walk_fn_params(
        &mut self,
        open: usize,
        end: usize,
        fn_scope: &mut HashSet<String>,
    ) -> usize {
        let Some(close) =
            skip_balanced_within(self.tokens, open, end, &Kind::LParen, &Kind::RParen)
        else {
            return open + 1;
        };
        let mut i = open + 1;
        while i < close {
            // Find the next top-level `,` separating parameters.
            let param_end = next_comma_at_depth0(self.tokens, i, close);
            // Find top-level `:` separating parameter name(s) from type annotation.
            if let Some(colon) = find_colon_at_depth0(self.tokens, i, param_end) {
                // Internal parameter name is the last identifier before `:`.
                if let Some(Kind::Ident { text, .. }) =
                    self.tokens[i..colon].iter().rev().find_map(|t| match &t.kind {
                        Kind::Ident { text, .. } if text != "_" => Some(&t.kind),
                        _ => None,
                    })
                {
                    fn_scope.insert(text.clone());
                }
                // Visit the parameter type and any default value after `:`.
                self.walk_range(colon + 1, param_end);
            } else {
                self.walk_range(i, param_end);
            }
            i = (param_end + 1).min(close);
        }
        close + 1
    }

    /// If `{ ... }` starts with a closure header (`[weak self] a, b in` or `(a: T) -> R in`),
    /// bind its parameter names into `scope`, visit any type annotations, and return the
    /// index right after `in`. Otherwise return `body_start`.
    fn collect_closure_header(
        &mut self,
        body_start: usize,
        body_end: usize,
        scope: &mut HashSet<String>,
    ) -> usize {
        // Scan up to the first `in` at depth 0 before any statement separator (`;`, `{`, `}`).
        let mut i = body_start;
        let mut depth = 0usize;
        let mut in_idx = None;
        while i < body_end {
            match &self.tokens[i].kind {
                Kind::LParen | Kind::LBracket => depth += 1,
                Kind::RParen | Kind::RBracket => depth = depth.saturating_sub(1),
                Kind::LBrace | Kind::Semicolon => break,
                Kind::Ident { text, escaped: false } if depth == 0 && text == "in" => {
                    in_idx = Some(i);
                    break;
                }
                Kind::Ident { text, escaped: false }
                    if depth == 0
                        && matches!(
                            text.as_str(),
                            "for" | "if" | "guard" | "while" | "switch" | "return" | "let" | "var"
                        ) =>
                {
                    break;
                }
                _ => {}
            }
            i += 1;
        }

        let Some(in_pos) = in_idx else {
            return body_start;
        };

        let mut cur = body_start;
        // Optional capture list `[weak self, foo = bar]`.
        if cur < in_pos
            && self.tokens[cur].kind == Kind::LBracket
            && let Some(close) =
                skip_balanced_within(self.tokens, cur, in_pos, &Kind::LBracket, &Kind::RBracket)
        {
            self.walk_range(cur + 1, close);
            cur = close + 1;
        }

        // Parenthesized closure params `(a: T, b: U)` or bare `a, b`.
        if cur < in_pos && self.tokens[cur].kind == Kind::LParen {
            cur = self.walk_fn_params(cur, in_pos, scope);
            if cur < in_pos {
                self.walk_range(cur, in_pos);
            }
        } else {
            while cur < in_pos {
                if let Kind::Ident { text, escaped } = &self.tokens[cur].kind
                    && (*escaped || !is_keyword(text))
                    && text != "_"
                {
                    scope.insert(text.clone());
                }
                cur += 1;
            }
        }

        in_pos + 1
    }
}

fn parse_import(tokens: &[Token], import_idx: usize, offset: usize) -> Option<(ImportDecl, usize)> {
    let mut i = import_idx + 1;
    // Optional import kind: `import struct Foundation.URL`.
    if let Some(Kind::Ident { text, escaped: false }) = tokens.get(i).map(|t| &t.kind)
        && matches!(
            text.as_str(),
            "typealias"
                | "struct"
                | "class"
                | "enum"
                | "protocol"
                | "let"
                | "var"
                | "func"
                | "actor"
                | "macro"
        )
        && matches!(tokens.get(i + 1).map(|t| &t.kind), Some(Kind::Ident { .. }))
    {
        i += 1;
    }

    let Kind::Ident { text: root, .. } = &tokens.get(i)?.kind else {
        return None;
    };
    let module = root.clone();
    let mut spec = root.clone();
    i += 1;

    while i + 1 < tokens.len()
        && tokens[i].kind == Kind::Dot
        && !tokens[i].newline
        && let Kind::Ident { text: sub, .. } = &tokens[i + 1].kind
    {
        spec.push('.');
        spec.push_str(sub);
        i += 2;
    }

    Some((ImportDecl { module, spec, offset }, i))
}

fn record_decl(
    name: &str,
    is_file_private: bool,
    exports: &mut Vec<String>,
    file_privates: &mut Vec<String>,
) {
    if name == "_" {
        return;
    }
    if is_file_private {
        file_privates.push(name.to_owned());
    } else {
        exports.push(name.to_owned());
    }
}

/// Collect top-level `let`/`var` bound variable names (`let a = 1, b: T = 2` or `let (a, b) = x`).
fn collect_binding_names(tokens: &[Token], start: usize, out: &mut Vec<String>) -> usize {
    let mut i = start;
    let mut expect_name = true;
    let mut depth = 0usize;

    while i < tokens.len() {
        if i > start && tokens[i].newline && depth == 0 && !expect_name {
            break;
        }
        match &tokens[i].kind {
            Kind::LParen => {
                depth += 1;
                i += 1;
            }
            Kind::RParen => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            Kind::LBrace | Kind::Semicolon if depth == 0 => break,
            Kind::Ident { text, .. } if expect_name && text != "_" => {
                out.push(text.clone());
                if depth == 0 {
                    expect_name = false;
                }
                i += 1;
            }
            Kind::Colon | Kind::Equal if depth == 0 => {
                expect_name = false;
                // Skip the type annotation / initializer expression until `,` or newline/brace.
                i += 1;
                let mut expr_depth = 0usize;
                while i < tokens.len() {
                    if expr_depth == 0
                        && (tokens[i].newline
                            || matches!(
                                tokens[i].kind,
                                Kind::Comma | Kind::Semicolon | Kind::LBrace
                            ))
                    {
                        break;
                    }
                    match tokens[i].kind {
                        Kind::LParen | Kind::LBracket | Kind::LBrace => expr_depth += 1,
                        Kind::RParen | Kind::RBracket | Kind::RBrace => {
                            expr_depth = expr_depth.saturating_sub(1);
                        }
                        _ => {}
                    }
                    i += 1;
                }
            }
            Kind::Comma if depth == 0 => {
                expect_name = true;
                i += 1;
            }
            _ => i += 1,
        }
    }
    i
}

/// Collect bound names immediately following local `let`/`var`, stopping at `:` or `=` or `,`
/// so the caller still walks the type annotation and initializer expression for references.
fn collect_local_pattern(
    tokens: &[Token],
    start: usize,
    end: usize,
    out: &mut Vec<String>,
) -> usize {
    let mut i = start;
    if i < end
        && tokens[i].kind == Kind::LParen
        && let Some(close) = skip_balanced_within(tokens, i, end, &Kind::LParen, &Kind::RParen)
    {
        for tok in &tokens[i + 1..close] {
            if let Kind::Ident { text, escaped } = &tok.kind
                && (*escaped || !is_keyword(text))
                && text != "_"
            {
                out.push(text.clone());
            }
        }
        return close + 1;
    }
    if i < end
        && let Kind::Ident { text, escaped } = &tokens[i].kind
        && (*escaped || !is_keyword(text))
    {
        if text != "_" {
            out.push(text.clone());
        }
        i += 1;
    }
    i
}

/// Check if `{` at `brace_idx` opens a `struct`/`class`/`actor`/`enum`/`protocol`/`extension` body.
fn opens_type_body(tokens: &[Token], range_start: usize, brace_idx: usize) -> bool {
    let mut i = brace_idx;
    let mut depth = 0usize;
    while i > range_start {
        i -= 1;
        match &tokens[i].kind {
            Kind::RParen | Kind::RBracket | Kind::RAngle => depth += 1,
            Kind::LParen | Kind::LBracket | Kind::LAngle => depth = depth.saturating_sub(1),
            Kind::LBrace | Kind::RBrace | Kind::Semicolon | Kind::Equal if depth == 0 => {
                return false;
            }
            Kind::Ident { text, escaped: false } if depth == 0 => {
                if matches!(
                    text.as_str(),
                    "struct" | "class" | "actor" | "enum" | "protocol" | "extension"
                ) {
                    return true;
                }
                if matches!(
                    text.as_str(),
                    "func"
                        | "init"
                        | "deinit"
                        | "subscript"
                        | "if"
                        | "else"
                        | "for"
                        | "while"
                        | "switch"
                        | "guard"
                        | "do"
                        | "catch"
                        | "get"
                        | "set"
                        | "willSet"
                        | "didSet"
                        | "defer"
                ) {
                    return false;
                }
            }
            _ => {}
        }
    }
    false
}

/// Pre-scan depth-1 member declarations inside a type/extension body so methods and
/// properties declared later in the type shadow top-level symbols of the same name.
fn prescan_type_members(tokens: &[Token], start: usize, end: usize, scope: &mut HashSet<String>) {
    let mut i = start;
    let mut depth = 0usize;
    while i < end {
        match &tokens[i].kind {
            Kind::LBrace | Kind::LParen | Kind::LBracket => {
                depth += 1;
                i += 1;
            }
            Kind::RBrace | Kind::RParen | Kind::RBracket => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            Kind::Ident { text, escaped: false } if depth == 0 && !prev_is_dot(tokens, i) => {
                match text.as_str() {
                    "func" | "struct" | "class" | "actor" | "enum" | "protocol" | "typealias"
                    | "associatedtype" | "case" => {
                        if let Some(Kind::Ident { text: name, .. }) =
                            tokens.get(i + 1).map(|t| &t.kind)
                            && name != "_"
                        {
                            scope.insert(name.clone());
                        }
                        i += 1;
                    }
                    "let" | "var" => {
                        if let Some(Kind::Ident { text: name, .. }) =
                            tokens.get(i + 1).map(|t| &t.kind)
                            && name != "_"
                        {
                            scope.insert(name.clone());
                        }
                        i += 1;
                    }
                    _ => i += 1,
                }
            }
            _ => i += 1,
        }
    }
}

fn find_decl_body_brace(tokens: &[Token], start: usize, end: usize) -> Option<usize> {
    let mut i = start;
    let mut depth = 0usize;
    while i < end {
        match &tokens[i].kind {
            Kind::LParen | Kind::LBracket | Kind::LAngle => depth += 1,
            Kind::RParen | Kind::RBracket | Kind::RAngle => depth = depth.saturating_sub(1),
            Kind::LBrace if depth == 0 => return Some(i),
            Kind::Semicolon if depth == 0 => return None,
            // A protocol requirement has no body; stop if a new declaration keyword starts on a new line.
            Kind::Ident { text, escaped: false }
                if depth == 0
                    && tokens[i].newline
                    && matches!(
                        text.as_str(),
                        "func"
                            | "var"
                            | "let"
                            | "init"
                            | "subscript"
                            | "struct"
                            | "class"
                            | "enum"
                            | "actor"
                            | "protocol"
                            | "typealias"
                            | "associatedtype"
                            | "public"
                            | "internal"
                            | "private"
                            | "fileprivate"
                            | "package"
                            | "open"
                            | "static"
                            | "mutating"
                            | "nonmutating"
                            | "override"
                    ) =>
            {
                return None;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn find_angle_close(tokens: &[Token], open: usize, end: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, tok) in tokens.iter().enumerate().take(end).skip(open) {
        match tok.kind {
            Kind::LAngle => depth += 1,
            Kind::RAngle => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            Kind::LBrace | Kind::RBrace | Kind::Semicolon => return None,
            _ => {}
        }
    }
    None
}

fn next_comma_at_depth0(tokens: &[Token], start: usize, end: usize) -> usize {
    let mut depth = 0usize;
    for (i, tok) in tokens.iter().enumerate().take(end).skip(start) {
        match tok.kind {
            Kind::LParen | Kind::LBracket | Kind::LBrace | Kind::LAngle => depth += 1,
            Kind::RParen | Kind::RBracket | Kind::RBrace | Kind::RAngle => {
                depth = depth.saturating_sub(1);
            }
            Kind::Comma if depth == 0 => return i,
            _ => {}
        }
    }
    end
}

fn find_colon_at_depth0(tokens: &[Token], start: usize, end: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, tok) in tokens.iter().enumerate().take(end).skip(start) {
        match tok.kind {
            Kind::LParen | Kind::LBracket | Kind::LBrace | Kind::LAngle => depth += 1,
            Kind::RParen | Kind::RBracket | Kind::RBrace | Kind::RAngle => {
                depth = depth.saturating_sub(1);
            }
            Kind::Colon if depth == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

fn skip_balanced(tokens: &[Token], open_idx: usize, open: &Kind, close: &Kind) -> Option<usize> {
    skip_balanced_within(tokens, open_idx, tokens.len(), open, close)
}

fn skip_balanced_within(
    tokens: &[Token],
    open_idx: usize,
    end: usize,
    open: &Kind,
    close: &Kind,
) -> Option<usize> {
    let mut depth = 0usize;
    for (i, tok) in tokens.iter().enumerate().take(end).skip(open_idx) {
        if &tok.kind == open {
            depth += 1;
        } else if &tok.kind == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn prev_is_dot(tokens: &[Token], i: usize) -> bool {
    i > 0 && tokens[i - 1].kind == Kind::Dot
}

fn prev_continues_decl(tokens: &[Token], i: usize) -> bool {
    if i == 0 {
        return false;
    }
    match &tokens[i - 1].kind {
        Kind::AtIdent(_) | Kind::RParen => true,
        Kind::Ident { text, escaped: false } => matches!(
            text.as_str(),
            "public"
                | "open"
                | "internal"
                | "package"
                | "private"
                | "fileprivate"
                | "final"
                | "indirect"
                | "nonisolated"
                | "isolated"
                | "distributed"
                | "static"
                | "class"
                | "lazy"
                | "weak"
                | "unowned"
                | "override"
                | "mutating"
                | "nonmutating"
                | "convenience"
                | "required"
                | "optional"
                | "prefix"
                | "postfix"
                | "infix"
                | "async"
        ),
        _ => false,
    }
}

fn is_compiler_directive(name: &str) -> bool {
    matches!(
        name,
        "if" | "elseif"
            | "else"
            | "endif"
            | "available"
            | "unavailable"
            | "selector"
            | "keyPath"
            | "sourceLocation"
            | "warning"
            | "error"
            | "file"
            | "fileID"
            | "filePath"
            | "line"
            | "column"
            | "function"
            | "dsohandle"
            | "colorLiteral"
            | "imageLiteral"
            | "fileLiteral"
    )
}

fn is_keyword(word: &str) -> bool {
    matches!(
        word,
        "associatedtype"
            | "class"
            | "deinit"
            | "enum"
            | "extension"
            | "fileprivate"
            | "func"
            | "import"
            | "init"
            | "inout"
            | "internal"
            | "let"
            | "open"
            | "operator"
            | "private"
            | "precedencegroup"
            | "protocol"
            | "public"
            | "rethrows"
            | "static"
            | "struct"
            | "subscript"
            | "typealias"
            | "var"
            | "break"
            | "case"
            | "catch"
            | "continue"
            | "default"
            | "defer"
            | "do"
            | "else"
            | "fallthrough"
            | "for"
            | "guard"
            | "if"
            | "in"
            | "repeat"
            | "return"
            | "throw"
            | "switch"
            | "where"
            | "while"
            | "Any"
            | "as"
            | "false"
            | "is"
            | "nil"
            | "self"
            | "Self"
            | "super"
            | "throws"
            | "true"
            | "try"
            | "await"
            | "async"
            | "actor"
            | "some"
            | "any"
            | "package"
            | "macro"
            | "borrowing"
            | "consuming"
            | "sending"
            | "nonisolated"
            | "isolated"
            | "distributed"
            | "final"
            | "indirect"
            | "lazy"
            | "mutating"
            | "nonmutating"
            | "optional"
            | "override"
            | "required"
            | "convenience"
            | "weak"
            | "unowned"
            | "get"
            | "set"
            | "willSet"
            | "didSet"
            | "Type"
            | "Protocol"
            | "none"
            | "prefix"
            | "postfix"
            | "infix"
            | "each"
            | "consume"
            | "copy"
            | "discard"
    )
}
