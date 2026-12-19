// Copyright (c) 2026 The Billy Company
//! Swift Package Manager (`Package.swift`) manifest discovery and static parsing.
//!
//! `Package.swift` is parsed statically without invoking `swiftc`, so surveys stay
//! millisecond-fast, platform-independent (Linux/macOS/Windows), and never execute
//! untrusted manifest code. Also distinguishes real SPM manifests from ordinary
//! Swift source files that happen to be named `Package.swift`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::lex::{Kind, Token, tokenize};

/// Cached parsed `Package.swift` manifests for one invocation.
#[derive(Default)]
pub(crate) struct Cache {
    manifests: BTreeMap<PathBuf, Option<Manifest>>,
}

/// One target declared in `Package.swift`.
#[derive(Debug, Clone)]
pub(super) struct Target {
    pub name: String,
    /// Manifest-relative directory path (posix, no leading/trailing slash).
    pub path: String,
    /// Manifest-relative excluded subpaths declared on this target.
    pub exclude: Vec<String>,
}

/// Parsed fields of a `Package.swift` manifest.
#[derive(Debug, Clone)]
pub(super) struct Manifest {
    pub name: Option<String>,
    pub targets: Vec<Target>,
}

/// Whether `text` is genuinely a `SwiftPM` `Package.swift` or `CocoaPods` `.podspec`
/// manifest rather than an ordinary Swift source file named `Package.swift`.
pub(super) fn is_manifest(name: &str, text: &str) -> bool {
    if name == "Package.swift" {
        let head: String = text.lines().take(32).collect::<Vec<_>>().join("\n");
        return head.contains("swift-tools-version") || head.contains("import PackageDescription");
    }
    if std::path::Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("podspec"))
    {
        return text.contains("Pod::Spec.new");
    }
    false
}

/// Extract the package name declared in `Package.swift` or a `.podspec` manifest.
pub(super) fn declared_name(text: &str) -> Option<String> {
    if is_manifest("Package.swift", text) {
        return parse(text).and_then(|m| m.name);
    }
    if text.contains("Pod::Spec.new") {
        return parse_podspec_name(text);
    }
    None
}

fn parse_podspec_name(text: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            continue;
        }
        let Some((_, rhs)) = trimmed.split_once(".name") else { continue };
        let rhs = rhs.trim_start();
        let Some(rhs) = rhs.strip_prefix('=') else { continue };
        let rhs = rhs.trim();
        for quote in ['\'', '"'] {
            if let Some(inner) = rhs.strip_prefix(quote)
                && let Some((name, _)) = inner.split_once(quote)
                && !name.is_empty()
            {
                return Some(name.to_owned());
            }
        }
    }
    None
}

fn has_podspec(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else { return false };
    entries.flatten().any(|entry| {
        let path = entry.path();
        path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("podspec"))
            && path.is_file()
            && fs::read_to_string(&path).is_ok_and(|text| text.contains("Pod::Spec.new"))
    })
}

impl Cache {
    /// Load and cache the `Package.swift` governing `module_root`, if one exists at
    /// `module_root` or its immediate parent (standard `root Sources` SPM layout).
    ///
    /// When `module_root` itself declares a `.podspec`, it is its own `CocoaPods`
    /// module and does not climb up to an enclosing `Package.swift`.
    pub(super) fn manifest_for(&mut self, module_root: &Path) -> Option<(PathBuf, Manifest)> {
        let parent = (!has_podspec(module_root)).then(|| module_root.parent()).flatten();
        let candidates = [Some(module_root), parent];
        for dir in candidates.into_iter().flatten() {
            let file = dir.join("Package.swift");
            if !file.is_file() {
                continue;
            }
            let parsed = self.manifests.entry(file.clone()).or_insert_with(|| {
                let text = fs::read_to_string(&file).ok()?;
                if !is_manifest("Package.swift", &text) {
                    return None;
                }
                parse(&text)
            });
            if let Some(manifest) = parsed.clone() {
                return Some((dir.to_path_buf(), manifest));
            }
        }
        None
    }
}

/// Statically parse a `Package.swift` manifest using the Swift lexer.
pub(super) fn parse(text: &str) -> Option<Manifest> {
    let tokens = tokenize("Package.swift", text).ok()?;
    let mut i = 0;
    while i < tokens.len() {
        if matches!(&tokens[i].kind, Kind::Ident { text, .. } if text == "Package")
            && matches!(tokens.get(i + 1).map(|t| &t.kind), Some(Kind::LParen))
        {
            let close = matching_delim(&tokens, i + 1, &Kind::LParen, &Kind::RParen)?;
            return Some(parse_package_args(&tokens[i + 2..close]));
        }
        i += 1;
    }
    None
}

fn parse_package_args(args: &[Token]) -> Manifest {
    let mut name = None;
    let mut targets = Vec::new();
    let mut i = 0;
    let mut depth = 0usize;

    while i < args.len() {
        match &args[i].kind {
            Kind::LParen | Kind::LBracket | Kind::LBrace => depth += 1,
            Kind::RParen | Kind::RBracket | Kind::RBrace => depth = depth.saturating_sub(1),
            Kind::Ident { text, .. }
                if depth == 0 && matches!(args.get(i + 1).map(|t| &t.kind), Some(Kind::Colon)) =>
            {
                if text == "name"
                    && let Some(Kind::StringLit(val)) = args.get(i + 2).map(|t| &t.kind)
                {
                    name = Some(val.clone());
                } else if text == "targets"
                    && matches!(args.get(i + 2).map(|t| &t.kind), Some(Kind::LBracket))
                    && let Some(end) = matching_delim(args, i + 2, &Kind::LBracket, &Kind::RBracket)
                {
                    targets = parse_targets(&args[i + 3..end]);
                    i = end;
                }
            }
            _ => {}
        }
        i += 1;
    }

    Manifest { name, targets }
}

fn parse_targets(tokens: &[Token]) -> Vec<Target> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut depth = 0usize;

    while i < tokens.len() {
        match &tokens[i].kind {
            Kind::LParen | Kind::LBracket | Kind::LBrace => depth += 1,
            Kind::RParen | Kind::RBracket | Kind::RBrace => depth = depth.saturating_sub(1),
            Kind::Dot if depth == 0 => {
                if let Some(Kind::Ident { text: kind, .. }) = tokens.get(i + 1).map(|t| &t.kind)
                    && matches!(tokens.get(i + 2).map(|t| &t.kind), Some(Kind::LParen))
                    && let Some(end) = matching_delim(tokens, i + 2, &Kind::LParen, &Kind::RParen)
                {
                    if let Some(target) = parse_target_call(kind, &tokens[i + 3..end]) {
                        out.push(target);
                    }
                    i = end;
                }
            }
            _ => {}
        }
        i += 1;
    }

    out
}

fn parse_target_call(kind: &str, args: &[Token]) -> Option<Target> {
    let default_prefix = match kind {
        "target" | "executableTarget" | "macro" | "systemLibrary" => "Sources",
        "testTarget" => "Tests",
        "plugin" => "Plugins",
        _ => return None,
    };

    let mut name = None;
    let mut path = None;
    let mut exclude = Vec::new();
    let mut i = 0;
    let mut depth = 0usize;

    while i < args.len() {
        match &args[i].kind {
            Kind::LParen | Kind::LBracket | Kind::LBrace => depth += 1,
            Kind::RParen | Kind::RBracket | Kind::RBrace => depth = depth.saturating_sub(1),
            Kind::Ident { text, .. }
                if depth == 0 && matches!(args.get(i + 1).map(|t| &t.kind), Some(Kind::Colon)) =>
            {
                if text == "name"
                    && let Some(Kind::StringLit(val)) = args.get(i + 2).map(|t| &t.kind)
                {
                    name = Some(val.clone());
                } else if text == "path"
                    && let Some(Kind::StringLit(val)) = args.get(i + 2).map(|t| &t.kind)
                {
                    path = Some(normalize_rel(val));
                } else if text == "exclude"
                    && matches!(args.get(i + 2).map(|t| &t.kind), Some(Kind::LBracket))
                    && let Some(end) = matching_delim(args, i + 2, &Kind::LBracket, &Kind::RBracket)
                {
                    exclude = collect_string_lits(&args[i + 3..end]);
                    i = end;
                }
            }
            _ => {}
        }
        i += 1;
    }

    let name = name?;
    let path = path.unwrap_or_else(|| format!("{default_prefix}/{name}"));
    Some(Target { name, path, exclude })
}

fn collect_string_lits(tokens: &[Token]) -> Vec<String> {
    tokens
        .iter()
        .filter_map(|t| match &t.kind {
            Kind::StringLit(s) => Some(normalize_rel(s)),
            _ => None,
        })
        .collect()
}

fn normalize_rel(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches("./").trim_end_matches('/');
    if trimmed.is_empty() { ".".to_owned() } else { trimmed.replace('\\', "/") }
}

fn matching_delim(tokens: &[Token], open_idx: usize, open: &Kind, close: &Kind) -> Option<usize> {
    let mut depth = 0usize;
    for (i, tok) in tokens.iter().enumerate().skip(open_idx) {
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
