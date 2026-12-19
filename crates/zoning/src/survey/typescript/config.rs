// Copyright (c) 2026 The Billy Company
//! Package and compiler configuration for TypeScript and JavaScript surveys.
//!
//! Reads `package.json` (`name`, `main`, `exports`, `imports`) and `tsconfig.json`
//! (`extends`, `compilerOptions.baseUrl`, `compilerOptions.paths`) once per package
//! per invocation-owned [`crate::survey::Session`]. JSONC comments and trailing commas
//! in `tsconfig.json` are stripped before structured JSON parsing.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

/// Invocation-owned cache of parsed `package.json` / `tsconfig.json` configs.
#[derive(Default)]
pub(crate) struct Cache {
    configs: HashMap<PathBuf, Arc<PackageConfig>>,
}

impl Cache {
    pub(super) fn get(&mut self, module_root: &Path) -> Arc<PackageConfig> {
        if let Some(cached) = self.configs.get(module_root) {
            return Arc::clone(cached);
        }
        let loaded = Arc::new(PackageConfig::load(module_root));
        self.configs.insert(module_root.to_path_buf(), Arc::clone(&loaded));
        loaded
    }
}

/// Resolved `package.json` and `tsconfig.json` facts for one governed package.
#[derive(Default)]
pub(super) struct PackageConfig {
    /// Directory containing `package.json` (or `module_root` when none exists).
    pub package_dir: PathBuf,
    /// Package `"name"` from `package.json`, if declared.
    pub name: Option<String>,
    /// Package `"main"` entry from `package.json`, if declared.
    pub main: Option<String>,
    /// Flattened `"exports"` entries: `(subpath_pattern, candidate_targets)`.
    pub exports: Vec<(String, Vec<String>)>,
    /// Flattened `"imports"` entries: `(#pattern, candidate_targets)`.
    pub imports: Vec<(String, Vec<String>)>,
    /// Resolved `compilerOptions.baseUrl`, if configured.
    pub base_url: Option<PathBuf>,
    /// Base directory for `compilerOptions.paths` (either `baseUrl` or the declaring tsconfig dir).
    pub paths_base: Option<PathBuf>,
    /// `compilerOptions.paths` entries: `(pattern, targets)`.
    pub paths: Vec<(String, Vec<String>)>,
}

impl PackageConfig {
    fn load(module_root: &Path) -> Self {
        let package_dir = find_package_dir(module_root);
        let mut config = Self { package_dir: package_dir.clone(), ..Self::default() };

        if let Ok(text) = fs::read_to_string(package_dir.join("package.json"))
            && let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text)
        {
            config.name = map.get("name").and_then(Value::as_str).map(str::to_owned);
            config.main = map.get("main").and_then(Value::as_str).map(str::to_owned);
            if let Some(exports) = map.get("exports") {
                config.exports = parse_exports(exports);
            }
            if let Some(imports) = map.get("imports") {
                config.imports = parse_subpath_map(imports);
            }
        }

        let tsconfig_path = [module_root.join("tsconfig.json"), package_dir.join("tsconfig.json")]
            .into_iter()
            .find(|p| p.is_file());
        if let Some(tsconfig) = tsconfig_path {
            let mut visited = HashSet::new();
            let resolved = load_tsconfig(&tsconfig, &mut visited);
            config.base_url = resolved.base_url;
            config.paths_base = resolved.paths_base;
            config.paths = resolved.paths;
        }

        config
    }
}

/// Read `"name"` from a `package.json` string.
pub(super) fn declared_name(manifest: &str) -> Option<String> {
    let Value::Object(map) = serde_json::from_str::<Value>(manifest).ok()? else {
        return None;
    };
    map.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned)
}

fn find_package_dir(module_root: &Path) -> PathBuf {
    if module_root.join("package.json").is_file() {
        return module_root.to_path_buf();
    }
    if let Some(parent) = module_root.parent()
        && parent.join("package.json").is_file()
    {
        return parent.to_path_buf();
    }
    module_root.to_path_buf()
}

fn parse_exports(value: &Value) -> Vec<(String, Vec<String>)> {
    match value {
        Value::String(s) => vec![(".".to_owned(), vec![s.clone()])],
        Value::Array(_) => {
            let targets = flatten_targets(value);
            if targets.is_empty() { Vec::new() } else { vec![(".".to_owned(), targets)] }
        }
        Value::Object(map) => {
            let has_subpaths = map.keys().any(|k| k.starts_with('.'));
            if has_subpaths {
                map.iter()
                    .filter(|(k, _)| k.starts_with('.'))
                    .map(|(k, v)| (k.clone(), flatten_targets(v)))
                    .filter(|(_, targets)| !targets.is_empty())
                    .collect()
            } else {
                let targets = flatten_targets(value);
                if targets.is_empty() { Vec::new() } else { vec![(".".to_owned(), targets)] }
            }
        }
        _ => Vec::new(),
    }
}

fn parse_subpath_map(value: &Value) -> Vec<(String, Vec<String>)> {
    let Value::Object(map) = value else {
        return Vec::new();
    };
    map.iter()
        .map(|(k, v)| (k.clone(), flatten_targets(v)))
        .filter(|(_, targets)| !targets.is_empty())
        .collect()
}

/// Flatten a Node `exports`/`imports` target (string, array, or condition object) into
/// candidate target strings, preferring source/type conditions first.
fn flatten_targets(value: &Value) -> Vec<String> {
    let mut out = Vec::new();
    collect_targets(value, &mut out);
    out
}

fn collect_targets(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(s) => {
            if !out.contains(s) {
                out.push(s.clone());
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_targets(item, out);
            }
        }
        Value::Object(map) => {
            // Check well-known conditions in priority order, then any remaining conditions.
            const PREFERRED: &[&str] =
                &["types", "import", "module", "node", "react-native", "require", "default"];
            for &key in PREFERRED {
                if let Some(val) = map.get(key) {
                    collect_targets(val, out);
                }
            }
            for (key, val) in map {
                if !PREFERRED.contains(&key.as_str()) {
                    collect_targets(val, out);
                }
            }
        }
        _ => {}
    }
}

#[derive(Default)]
struct TsConfig {
    base_url: Option<PathBuf>,
    paths_base: Option<PathBuf>,
    paths: Vec<(String, Vec<String>)>,
}

fn load_tsconfig(path: &Path, visited: &mut HashSet<PathBuf>) -> TsConfig {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if visited.len() >= 16 || !visited.insert(canonical) {
        return TsConfig::default();
    }
    let Ok(raw) = fs::read_to_string(path) else {
        return TsConfig::default();
    };
    let cleaned = strip_jsonc(&raw);
    let Ok(Value::Object(root)) = serde_json::from_str::<Value>(&cleaned) else {
        return TsConfig::default();
    };
    let dir = path.parent().unwrap_or_else(|| Path::new("."));

    // Follow `extends` (string or array of strings, relative paths only).
    let mut merged = TsConfig::default();
    if let Some(extends) = root.get("extends") {
        let parents: Vec<&str> = match extends {
            Value::String(s) => vec![s.as_str()],
            Value::Array(arr) => arr.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        for parent in parents {
            if let Some(parent_path) = resolve_extends(dir, parent) {
                let inherited = load_tsconfig(&parent_path, visited);
                if inherited.base_url.is_some() {
                    merged.base_url = inherited.base_url;
                }
                if !inherited.paths.is_empty() {
                    merged.paths = inherited.paths;
                    merged.paths_base = inherited.paths_base;
                }
            }
        }
    }

    if let Some(Value::Object(opts)) = root.get("compilerOptions") {
        if let Some(base) = opts.get("baseUrl").and_then(Value::as_str) {
            merged.base_url = Some(dir.join(base));
        }
        if let Some(Value::Object(paths_obj)) = opts.get("paths") {
            let mut entries = Vec::new();
            for (pattern, val) in paths_obj {
                if let Value::Array(arr) = val {
                    let targets: Vec<String> =
                        arr.iter().filter_map(Value::as_str).map(str::to_owned).collect();
                    if !targets.is_empty() {
                        entries.push((pattern.clone(), targets));
                    }
                }
            }
            merged.paths = entries;
            merged.paths_base = Some(merged.base_url.clone().unwrap_or_else(|| dir.to_path_buf()));
        }
    }

    merged
}

fn resolve_extends(dir: &Path, spec: &str) -> Option<PathBuf> {
    if !spec.starts_with('.') {
        return None;
    }
    let direct = dir.join(spec);
    if direct.is_file() {
        return Some(direct);
    }
    let with_json = dir.join(format!("{spec}.json"));
    if with_json.is_file() {
        return Some(with_json);
    }
    let index = direct.join("tsconfig.json");
    index.is_file().then_some(index)
}

/// Strip `//` line comments, `/* ... */` block comments, and trailing commas from JSONC
/// while preserving string literals verbatim.
pub(super) fn strip_jsonc(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut no_comments = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let mut in_string = false;

    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            no_comments.push(b);
            if b == b'\\' && i + 1 < bytes.len() {
                no_comments.push(bytes[i + 1]);
                i += 2;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_string = true;
            no_comments.push(b);
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    no_comments.push(b'\n');
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        no_comments.push(b);
        i += 1;
    }

    // Second pass: remove trailing commas before `}` or `]` outside strings.
    let mut out = Vec::with_capacity(no_comments.len());
    let mut j = 0;
    in_string = false;
    while j < no_comments.len() {
        let b = no_comments[j];
        if in_string {
            out.push(b);
            if b == b'\\' && j + 1 < no_comments.len() {
                out.push(no_comments[j + 1]);
                j += 2;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            j += 1;
            continue;
        }
        if b == b'"' {
            in_string = true;
            out.push(b);
            j += 1;
            continue;
        }
        if b == b',' {
            let mut k = j + 1;
            while k < no_comments.len() && no_comments[k].is_ascii_whitespace() {
                k += 1;
            }
            if matches!(no_comments.get(k), Some(b'}' | b']')) {
                j += 1;
                continue;
            }
        }
        out.push(b);
        j += 1;
    }
    String::from_utf8(out).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jsonc_strips_comments_and_trailing_commas_without_touching_strings() {
        let raw = r#"{
            // line comment
            "compilerOptions": {
                /* block comment */
                "paths": {
                    "@/*": ["./src/*"], // trailing comma
                },
                "note": "https://example.com /* not a comment */",
            },
        }"#;
        let cleaned = strip_jsonc(raw);
        let parsed: Value = serde_json::from_str(&cleaned)
            .unwrap_or_else(|e| panic!("cleaned JSONC should parse: {e}\n{cleaned}"));
        assert_eq!(parsed["compilerOptions"]["paths"]["@/*"][0], "./src/*");
        assert_eq!(
            parsed["compilerOptions"]["note"],
            "https://example.com /* not a comment */"
        );
    }

    #[test]
    fn declared_name_reads_scoped_and_unscoped_package_names() {
        assert_eq!(declared_name(r#"{"name": "@leif/browser"}"#).as_deref(), Some("@leif/browser"));
        assert_eq!(declared_name(r#"{"name": "plain"}"#).as_deref(), Some("plain"));
        assert_eq!(declared_name(r#"{"private": true}"#), None);
    }
}
