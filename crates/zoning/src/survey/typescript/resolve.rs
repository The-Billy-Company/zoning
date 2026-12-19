// Copyright (c) 2026 The Billy Company
//! TypeScript and JavaScript specifier resolution to the shared zoning graph.
//!
//! Turns extracted specifiers into [`Destination::Local`], [`Destination::Outside`],
//! or [`Destination::Escape`] using the admitted source set plus `package.json`
//! (`name`, `main`, `exports`, `imports`) and `tsconfig.json` (`baseUrl`, `paths`).

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use super::config::PackageConfig;
use super::parse::{self, SpecKind};
use crate::Result;
use crate::survey::{Context, Destination, Reference};

/// Extension probe order when resolving extensionless local specifiers or directory indexes.
const PROBE_EXTENSIONS: &[&str] =
    &["ts", "tsx", "mts", "cts", "d.ts", "d.mts", "d.cts", "js", "jsx", "mjs", "cjs"];

pub(super) fn references(context: &Context<'_>) -> Result<Vec<Reference>> {
    let known: HashSet<&str> = context.sources.iter().map(|s| s.path.as_str()).collect();
    let config = context.session.typescript.borrow_mut().get(context.module_root);
    let own_pkg = if context.package.is_empty() {
        config.name.as_deref().unwrap_or("")
    } else {
        context.package
    };
    let module_root_norm = normalize_path(context.module_root);

    let mut out = Vec::new();
    for source in context.sources {
        let specs = parse::extract(&source.path, &source.text)?;
        for spec in specs {
            if spec.specifier.is_empty() {
                continue;
            }
            let destination = resolve_spec(
                &source.path,
                &spec.specifier,
                spec.kind,
                own_pkg,
                &config,
                &module_root_norm,
                &known,
            );
            out.push(Reference {
                source: source.path.clone(),
                offset: spec.offset,
                spec: spec.specifier,
                destination,
            });
        }
    }
    Ok(out)
}

fn resolve_spec(
    src: &str,
    raw_spec: &str,
    kind: SpecKind,
    own_pkg: &str,
    config: &PackageConfig,
    module_root: &Path,
    known: &HashSet<&str>,
) -> Destination {
    // 1. Triple-slash `/// <reference path="..." />` is always a local file path.
    if kind == SpecKind::TripleSlashPath {
        return resolve_relative(src, raw_spec, known);
    }

    // 2. Relative specifiers (`./...`, `../...`, `.`, `..`).
    if is_relative(raw_spec) {
        return resolve_relative(src, raw_spec, known);
    }

    // 3. Package subpath imports (`#...` from `package.json` `"imports"`).
    if raw_spec.starts_with('#') {
        if let Some(dest) = resolve_subpath_imports(raw_spec, config, module_root, known) {
            return dest;
        }
        return Destination::Outside(raw_spec.to_owned());
    }

    // 4. Package self-reference (`@scope/pkg` or `@scope/pkg/subpath` matching own package).
    if !own_pkg.is_empty()
        && (raw_spec == own_pkg
            || raw_spec.strip_prefix(own_pkg).is_some_and(|r| r.starts_with('/')))
        && let Some(dest) = resolve_self_package(raw_spec, own_pkg, config, module_root, known)
    {
        return dest;
    }

    // 5. `tsconfig.json` `compilerOptions.paths` and `baseUrl`.
    if let Some(dest) = resolve_tsconfig_paths(raw_spec, config, module_root, known) {
        return dest;
    }

    // 6. External package or Node built-in.
    Destination::Outside(external_package(raw_spec))
}

fn is_relative(spec: &str) -> bool {
    spec == "." || spec == ".." || spec.starts_with("./") || spec.starts_with("../")
}

fn strip_query_hash(spec: &str) -> &str {
    spec.split(['?', '#']).next().unwrap_or(spec)
}

fn count_parent_hops(spec: &str) -> u32 {
    strip_query_hash(spec).split('/').filter(|&seg| seg == "..").count() as u32
}

fn resolve_relative(src: &str, raw_spec: &str, known: &HashSet<&str>) -> Destination {
    let clean = strip_query_hash(raw_spec);
    let hops = count_parent_hops(clean);
    let Some(lexical) = lex_join(src, clean) else {
        return Destination::Escape;
    };
    let path = match_source(&lexical, known).unwrap_or(lexical);
    Destination::Local { path, hops }
}

/// Lexically resolve `dir(src) / spec`. Returns `None` if it climbs above the module root.
fn lex_join(src: &str, spec: &str) -> Option<String> {
    let mut parts: Vec<&str> =
        src.rsplit_once('/').map_or_else(Vec::new, |(dir, _)| dir.split('/').collect());
    for seg in spec.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

/// Match a module-relative candidate path against the admitted source set using
/// TypeScript/Node/Bundler resolution order:
/// 1. Exact match
/// 2. TypeScript ESM `.js`/`.jsx`/`.mjs`/`.cjs` -> `.ts`/`.tsx`/`.mts`/`.cts`/`.d.*` remapping
/// 3. Extensionless file (`base.<ext>`)
/// 4. Directory index (`base/index.<ext>`)
fn match_source(candidate: &str, known: &HashSet<&str>) -> Option<String> {
    let trimmed = candidate.trim_end_matches('/');
    if !trimmed.is_empty() && known.contains(trimmed) {
        return Some(trimmed.to_owned());
    }

    // TypeScript ESM extension remapping: `./foo.js` -> `foo.ts` / `foo.tsx` / `foo.d.ts`, etc.
    for (js_ext, ts_exts) in [
        (".js", &["ts", "tsx", "d.ts"][..]),
        (".jsx", &["tsx", "ts", "d.ts"][..]),
        (".mjs", &["mts", "d.mts"][..]),
        (".cjs", &["cts", "d.cts"][..]),
    ] {
        if let Some(stem) = trimmed.strip_suffix(js_ext) {
            for ext in ts_exts {
                let probe = format!("{stem}.{ext}");
                if known.contains(probe.as_str()) {
                    return Some(probe);
                }
            }
        }
    }

    // Extensionless file match
    if !trimmed.is_empty() {
        for ext in PROBE_EXTENSIONS {
            let probe = format!("{trimmed}.{ext}");
            if known.contains(probe.as_str()) {
                return Some(probe);
            }
        }
    }

    // Directory index match
    for ext in PROBE_EXTENSIONS {
        let probe = if trimmed.is_empty() {
            format!("index.{ext}")
        } else {
            format!("{trimmed}/index.{ext}")
        };
        if known.contains(probe.as_str()) {
            return Some(probe);
        }
    }

    None
}

fn resolve_subpath_imports(
    spec: &str,
    config: &PackageConfig,
    module_root: &Path,
    known: &HashSet<&str>,
) -> Option<Destination> {
    let targets = match_pattern_map(&config.imports, spec)?;
    let mut fallback = None;
    for target in targets {
        if is_relative(&target) {
            let abs = normalize_path(&config.package_dir.join(&target));
            let dest = map_absolute_to_module(&abs, module_root, known);
            if matches!(&dest, Destination::Local { path, .. } if known.contains(path.as_str())) {
                return Some(dest);
            }
            fallback.get_or_insert(dest);
        } else {
            fallback.get_or_insert_with(|| Destination::Outside(external_package(&target)));
        }
    }
    fallback
}

fn resolve_self_package(
    spec: &str,
    own_pkg: &str,
    config: &PackageConfig,
    module_root: &Path,
    known: &HashSet<&str>,
) -> Option<Destination> {
    let subpath =
        if spec == own_pkg { ".".to_owned() } else { format!("./{}", &spec[own_pkg.len() + 1..]) };

    if let Some(targets) = match_pattern_map(&config.exports, &subpath) {
        for target in targets {
            if is_relative(&target) {
                let abs = normalize_path(&config.package_dir.join(&target));
                if let Destination::Local { path, hops } =
                    map_absolute_to_module(&abs, module_root, known)
                    && known.contains(path.as_str())
                {
                    return Some(Destination::Local { path, hops });
                }
            }
        }
    }

    if subpath == "." {
        if let Some(main) = &config.main {
            let abs = normalize_path(&config.package_dir.join(main));
            if let Destination::Local { path, hops } =
                map_absolute_to_module(&abs, module_root, known)
                && known.contains(path.as_str())
            {
                return Some(Destination::Local { path, hops });
            }
        }
        if let Some(index) = match_source("", known) {
            return Some(Destination::Local { path: index, hops: 0 });
        }
    }

    None
}

fn resolve_tsconfig_paths(
    spec: &str,
    config: &PackageConfig,
    module_root: &Path,
    known: &HashSet<&str>,
) -> Option<Destination> {
    if let Some(targets) = match_pattern_map(&config.paths, spec) {
        let base = config.paths_base.as_deref().unwrap_or(&config.package_dir);
        for target in targets {
            // A `paths` entry pointing into `node_modules/` remaps an external package
            // (e.g. `"react-native": ["../../../node_modules/react-native-macos"]`),
            // not a local source file or an escape.
            if target.contains("node_modules/") || target.ends_with("node_modules") {
                return Some(Destination::Outside(external_package(spec)));
            }
            let abs = normalize_path(&base.join(&target));
            if let Destination::Local { path, hops } =
                map_absolute_to_module(&abs, module_root, known)
                && known.contains(path.as_str())
            {
                return Some(Destination::Local { path, hops });
            }
        }
    }

    if let Some(base_url) = &config.base_url {
        let abs = normalize_path(&base_url.join(spec));
        if let Destination::Local { path, hops } = map_absolute_to_module(&abs, module_root, known)
            && known.contains(path.as_str())
        {
            return Some(Destination::Local { path, hops });
        }
    }

    None
}

fn map_absolute_to_module(abs: &Path, module_root: &Path, known: &HashSet<&str>) -> Destination {
    let Ok(rel) = abs.strip_prefix(module_root) else {
        return Destination::Escape;
    };
    let rel_str =
        rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
    let path = match_source(&rel_str, known).unwrap_or(rel_str);
    Destination::Local { path, hops: 0 }
}

/// Match `spec` against a Node `exports`/`imports` or TypeScript `paths` table.
/// Exact matches win; otherwise the longest wildcard prefix (`prefix*suffix`) wins.
fn match_pattern_map(entries: &[(String, Vec<String>)], spec: &str) -> Option<Vec<String>> {
    if let Some((_, targets)) = entries.iter().find(|(k, _)| k == spec) {
        return Some(targets.clone());
    }
    let mut best: Option<(usize, Vec<String>)> = None;
    for (pattern, targets) in entries {
        let Some((prefix, suffix)) = pattern.split_once('*') else { continue };
        if spec.len() < prefix.len() + suffix.len() {
            continue;
        }
        if let Some(rest) = spec.strip_prefix(prefix)
            && let Some(matched) = rest.strip_suffix(suffix)
        {
            let score = prefix.len();
            if best.as_ref().is_none_or(|(best_score, _)| score > *best_score) {
                let expanded = targets.iter().map(|t| t.replace('*', matched)).collect();
                best = Some((score, expanded));
            }
        }
    }
    best.map(|(_, targets)| targets)
}

/// Normalize an external specifier to its npm package name or `node:<builtin>` name:
/// - `node:fs/promises` -> `node:fs`
/// - `@scope/pkg/sub/path` -> `@scope/pkg`
/// - `pkg/sub/path` -> `pkg`
pub(super) fn external_package(spec: &str) -> String {
    let clean = strip_query_hash(spec);
    if let Some(builtin) = clean.strip_prefix("node:") {
        let root = builtin.split('/').next().unwrap_or(builtin);
        return format!("node:{root}");
    }
    if clean.starts_with('@') {
        let mut parts = clean.split('/');
        if let (Some(scope), Some(pkg)) = (parts.next(), parts.next()) {
            return format!("{scope}/{pkg}");
        }
    }
    clean.split('/').next().unwrap_or(clean).to_owned()
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut lexical = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !lexical.pop() {
                    lexical.push(part);
                }
            }
            other => lexical.push(other),
        }
    }
    let mut tail = Vec::new();
    let mut walk = lexical.as_path();
    loop {
        if let Ok(real) = walk.canonicalize() {
            return tail.iter().rev().fold(real, |deep, name| deep.join(name));
        }
        match (walk.parent(), walk.file_name()) {
            (Some(up), Some(name)) => {
                tail.push(name);
                walk = up;
            }
            _ => return lexical,
        }
    }
}
