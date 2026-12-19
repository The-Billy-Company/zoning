// Copyright (c) 2026 The Billy Company
//! Unified TypeScript and JavaScript import extraction across parser backends.
//!
//! When the `ts-oxc` feature is enabled (the default), source files are parsed with
//! `oxc_parser` into a full AST and syntax errors fail closed. When `ts-oxc` is
//! disabled, the zero-dependency built-in lexer extracts the same import forms.
//! Triple-slash `/// <reference path="..." />` directives are scanned identically
//! for both backends.

use crate::Result;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SpecKind {
    Module,
    TripleSlashPath,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Spec {
    pub offset: usize,
    pub specifier: String,
    pub kind: SpecKind,
}

/// Extract all module references from one TypeScript or JavaScript source file.
#[allow(clippy::unnecessary_wraps, reason = "ts-oxc backend is fallible")]
pub(super) fn extract(path: &str, source: &str) -> Result<Vec<Spec>> {
    #[cfg(feature = "ts-oxc")]
    let mut specs = super::parse_oxc::extract(path, source)?;
    #[cfg(not(feature = "ts-oxc"))]
    let mut specs = {
        let _ = path;
        super::parse_lex::extract(source)
    };

    specs.extend(triple_slash_paths(source));
    specs.sort_by_key(|s| s.offset);
    Ok(specs)
}

/// Scan TypeScript `/// <reference path="..." />` directives from leading comments.
///
/// Per the TypeScript specification, triple-slash directives are only valid at the
/// top of a file (preceded only by comments and blank lines).
pub(super) fn triple_slash_paths(source: &str) -> Vec<Spec> {
    let mut out = Vec::new();
    let mut offset = 0usize;
    let mut in_block = false;

    for line in source.split_inclusive('\n') {
        let trimmed = line.trim();
        if in_block {
            if let Some(end) = trimmed.find("*/") {
                in_block = false;
                let rest = trimmed[end + 2..].trim();
                if !rest.is_empty() && !rest.starts_with("//") {
                    break;
                }
            }
            offset += line.len();
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with("#!") {
            offset += line.len();
            continue;
        }
        if trimmed.starts_with("/*") {
            if !trimmed.contains("*/") {
                in_block = true;
            }
            offset += line.len();
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("///") {
            if let Some(path) = parse_reference_path(rest) {
                let col_offset = line.find("///").unwrap_or(0);
                out.push(Spec {
                    offset: offset + col_offset,
                    specifier: path,
                    kind: SpecKind::TripleSlashPath,
                });
            }
            offset += line.len();
            continue;
        }
        if trimmed.starts_with("//") {
            offset += line.len();
            continue;
        }
        // First non-comment code line ends the triple-slash header region.
        break;
    }
    out
}

fn parse_reference_path(comment: &str) -> Option<String> {
    let trimmed = comment.trim();
    let inner = trimmed.strip_prefix("<reference")?.strip_suffix("/>")?.trim();
    let after_key = inner.strip_prefix("path")?.trim_start().strip_prefix('=')?.trim_start();
    let quote = after_key.bytes().next()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let rest = &after_key[1..];
    let end = rest.find(quote as char)?;
    let value = &rest[..end];
    (!value.is_empty()).then(|| value.to_owned())
}
