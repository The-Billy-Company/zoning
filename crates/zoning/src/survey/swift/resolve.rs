// Copyright (c) 2026 The Billy Company
//! Resolve Swift imports and intra-target symbol references into the shared graph.
//!
//! When a `Package.swift` governs `module_root` and declares multiple targets inside
//! it, each target owns its own file set and symbol namespace — symbols declared in
//! one target are never implicitly visible in another target, and `import OtherTarget`
//! crosses a module boundary (`Destination::Outside`). When governing a single target,
//! `CocoaPods` pod, or standalone Swift directory, all admitted `.swift` files form one
//! module namespace.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use super::manifest::Target;
use super::parse::{self, ParsedFile};
use crate::Result;
use crate::survey::{Context, Destination, Reference};

/// Produce every cross-module and intra-module reference for a Swift survey.
pub(super) fn references(context: &Context<'_>) -> Result<Vec<Reference>> {
    // Pass 1: tokenize & parse every admitted Swift source (failing closed on errors).
    let mut parsed: Vec<(&str, ParsedFile)> = Vec::with_capacity(context.sources.len());
    for source in context.sources {
        let file = parse::parse_file(&source.path, &source.text)?;
        parsed.push((source.path.as_str(), file));
    }

    // Partition files by SwiftPM target if a governing `Package.swift` splits this tree.
    let groups = partition_targets(context, &parsed);
    let mut references = Vec::new();

    for group in groups {
        // Build target-local symbol table: symbol -> sorted, deduped declaring file paths.
        let mut symbols: HashMap<&str, Vec<&str>> = HashMap::new();
        for &idx in &group.members {
            let (path, file) = &parsed[idx];
            for name in &file.exports {
                symbols.entry(name.as_str()).or_default().push(*path);
            }
        }
        for owners in symbols.values_mut() {
            owners.sort_unstable();
            owners.dedup();
        }
        let known: HashSet<&str> = symbols.keys().copied().collect();

        // Pass 2: emit cross-module `import` departures and intra-target symbol edges.
        for &idx in &group.members {
            let (src_path, file) = &parsed[idx];

            for imp in &file.imports {
                references.push(Reference {
                    source: (*src_path).to_owned(),
                    offset: imp.offset,
                    spec: imp.spec.clone(),
                    destination: Destination::Outside(imp.module.clone()),
                });
            }

            for sym_ref in parse::extract_references(file, &known, group.module_name.as_deref()) {
                let Some(owners) = symbols.get(sym_ref.name.as_str()) else {
                    continue;
                };
                for &dst_path in owners {
                    if dst_path == *src_path {
                        continue;
                    }
                    references.push(Reference {
                        source: (*src_path).to_owned(),
                        offset: sym_ref.offset,
                        spec: sym_ref.name.clone(),
                        destination: Destination::Local {
                            path: dst_path.to_owned(),
                            // Swift intra-module references are anchored at the module namespace
                            // with no relative `../` climb, matching Rust's `crate::` anchor.
                            hops: 0,
                        },
                    });
                }
            }
        }
    }

    Ok(references)
}

struct TargetGroup {
    module_name: Option<String>,
    members: Vec<usize>,
}

fn partition_targets(context: &Context<'_>, parsed: &[(&str, ParsedFile)]) -> Vec<TargetGroup> {
    let manifest = context.session.swift.borrow_mut().manifest_for(context.module_root);
    let Some((manifest_dir, manifest)) = manifest else {
        return vec![single_group(context.package, parsed.len())];
    };
    if manifest.targets.is_empty() {
        return vec![single_group(
            manifest.name.as_deref().unwrap_or(context.package),
            parsed.len(),
        )];
    }

    // Resolve each target's directory relative to `context.module_root`.
    let module_root =
        context.module_root.canonicalize().unwrap_or_else(|_| context.module_root.to_path_buf());
    let manifest_dir = manifest_dir.canonicalize().unwrap_or(manifest_dir);

    let mut target_prefixes: Vec<(&Target, String)> = Vec::new();
    for target in &manifest.targets {
        let abs = manifest_dir.join(&target.path);
        if let Ok(rel) = abs.strip_prefix(&module_root) {
            let prefix = posix_rel(rel);
            target_prefixes.push((target, prefix));
        } else if let Ok(rel) = module_root.strip_prefix(&abs) {
            // `module_root` lies inside a single target (e.g. `root Sources/MyLib`).
            let _ = rel;
            return vec![single_group(&target.name, parsed.len())];
        }
    }

    if target_prefixes.is_empty() {
        return vec![single_group(context.package, parsed.len())];
    }

    // Longest prefix wins when targets are nested.
    target_prefixes.sort_by_key(|a| std::cmp::Reverse(a.1.len()));

    let mut grouped: BTreeMap<Option<String>, Vec<usize>> = BTreeMap::new();
    for (idx, (path, _)) in parsed.iter().enumerate() {
        let owner = target_prefixes.iter().find_map(|(target, prefix)| {
            let within = if prefix.is_empty() {
                Some(*path)
            } else {
                path.strip_prefix(prefix.as_str()).and_then(|rest| rest.strip_prefix('/'))
            };
            let rel_to_target = within?;
            if is_excluded(rel_to_target, &target.exclude) {
                return None;
            }
            Some(target.name.clone())
        });
        grouped.entry(owner).or_default().push(idx);
    }

    grouped
        .into_iter()
        .map(|(name, members)| TargetGroup {
            module_name: name.or_else(|| non_empty(context.package)),
            members,
        })
        .collect()
}

fn single_group(package: &str, count: usize) -> TargetGroup {
    TargetGroup { module_name: non_empty(package), members: (0..count).collect() }
}

fn non_empty(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| s.to_owned())
}

fn posix_rel(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn is_excluded(rel: &str, exclude: &[String]) -> bool {
    exclude.iter().any(|ex| rel == ex || rel.starts_with(&format!("{ex}/")))
}
