// Copyright (c) 2026 The Billy Company
//! Swift import and intra-module symbol topology.
//!
//! Swift has two distinct dependency boundaries, both of which feed the shared
//! seven-law graph:
//! - Cross-module `import` declarations (`Foundation`, `AppKit`, sibling SPM
//!   targets, `CocoaPods` pods, C/Rust FFI bridge modules) become `Destination::Outside`
//!   governed by `use`.
//! - Within a single Swift module (SPM target, `CocoaPods` pod, or standalone tree),
//!   files share a flat namespace with no intra-module `import` statements. Top-level
//!   non-private declarations and lexically scoped symbol references across files
//!   become `Destination::Local` edges governed by `zones`, `seal`, `keep`, and `cycle`.

mod lex;
mod manifest;
mod parse;
mod resolve;

pub(crate) use manifest::Cache;

use std::path::Path;

use crate::Result;
use crate::survey::{Context, Dialect, Reference};

/// The Swift dialect — governs `.swift` files in `SwiftPM` packages, `CocoaPods` pods,
/// and standalone Swift trees.
pub(super) struct Swift;

impl Dialect for Swift {
    fn name(&self) -> &'static str {
        "swift"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["swift"]
    }

    fn manifests(&self) -> &'static [&'static str] {
        &["Package.swift", "*.podspec"]
    }

    fn is_manifest(&self, name: &str, content: &str) -> bool {
        manifest::is_manifest(name, content)
    }

    fn source_root(&self, package: &Path) -> &'static str {
        if package.join("Sources").is_dir() {
            "Sources"
        } else if package.join("src").is_dir() {
            "src"
        } else {
            "."
        }
    }

    fn declared(&self, manifest: &str) -> Option<String> {
        manifest::declared_name(manifest)
    }

    fn ambient(&self) -> &'static [&'static str] {
        SWIFT_AMBIENT
    }

    fn references(&self, context: &Context<'_>) -> Result<Vec<Reference>> {
        resolve::references(context)
    }

    fn escape_remedy(&self) -> &'static str {
        "keep Swift source inside the package; share another module through a declared SwiftPM target or CocoaPods dependency"
    }
}

/// Compiler-provided Swift standard library modules always available without
/// selecting an SDK framework or external dependency.
///
/// Platform SDK frameworks (`Foundation`, `AppKit`, `UIKit`, `SwiftUI`, `WebKit`,
/// `CryptoKit`, `Darwin`, `os`, `Metal`, etc.) are intentionally NOT ambient so
/// contracts can confine them to specific zones with `use`.
const SWIFT_AMBIENT: &[&str] = &[
    "Swift",
    "SwiftOnoneSupport",
    "_Concurrency",
    "_StringProcessing",
    "Observation",
    "Synchronization",
    "Distributed",
    "RegexBuilder",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::survey::{Destination, Session, Source};

    fn sources(files: &[(&str, &str)]) -> Vec<Source> {
        files
            .iter()
            .map(|(path, text)| Source { path: (*path).to_owned(), text: (*text).to_owned() })
            .collect()
    }

    #[test]
    fn extracts_all_swift_import_forms() {
        let code = r#"
import Foundation
import IOKit.ps
@testable import LeifAlmanacCore
@_exported import LeifLogCore
@_implementationOnly import CLeifSearchIndex
@preconcurrency public import AppKit
package import InternalKit
internal import CoreGraphics
private import Darwin.C.stdlib
import struct CryptoKit.SHA256
import func ObjectiveC.objc_getAssociatedObject
// import CommentedOut
/* outer /* import NestedComment */ import StillComment */
let s = "import NotAnImport \(RealType.value)"
"#;
        let srcs = sources(&[
            ("a.swift", code),
            ("b.swift", "struct RealType { static let value = 1 }\n"),
        ]);
        let session = Session::default();
        let ctx = Context {
            session: &session,
            module_root: Path::new("/__zoning_swift_unit__"),
            package: "Sample",
            sources: &srcs,
        };
        let refs = Swift.references(&ctx).unwrap_or_else(|e| panic!("swift failed: {e}"));

        let mut outside: Vec<String> = refs
            .iter()
            .filter_map(|r| match &r.destination {
                Destination::Outside(m) => Some(m.clone()),
                _ => None,
            })
            .collect();
        outside.sort();
        assert_eq!(
            outside,
            vec![
                "AppKit",
                "CLeifSearchIndex",
                "CoreGraphics",
                "CryptoKit",
                "Darwin",
                "Foundation",
                "IOKit",
                "InternalKit",
                "LeifAlmanacCore",
                "LeifLogCore",
                "ObjectiveC",
            ]
        );
        assert!(refs.iter().any(|r| {
            r.source == "a.swift"
                && r.spec == "RealType"
                && matches!(&r.destination, Destination::Local { path, hops: 0 } if path == "b.swift")
        }));
    }

    #[test]
    fn respects_access_control_and_shadowing() {
        let srcs = sources(&[
            (
                "types.swift",
                "public struct SharedModel {}\n\
                 private struct SecretHelper {}\n\
                 fileprivate func fileOnly() {}\n\
                 private(set) var globalFlag = false\n\
                 func topLevelHelper() {}\n",
            ),
            (
                "caller.swift",
                "struct Caller {\n\
                     let model: SharedModel\n\
                     let SecretHelper = 1\n\
                     func topLevelHelper() {}\n\
                     func run(globalFlag: Int) {\n\
                         topLevelHelper()\n\
                         let _ = globalFlag\n\
                         let _ = self.SharedModel\n\
                         foo(SharedModel: 1)\n\
                     }\n\
                 }\n\
                 func useFlag() -> Bool { globalFlag }\n",
            ),
        ]);
        let session = Session::default();
        let ctx = Context {
            session: &session,
            module_root: Path::new("/__zoning_swift_unit__"),
            package: "Sample",
            sources: &srcs,
        };
        let refs = Swift.references(&ctx).unwrap_or_else(|e| panic!("swift failed: {e}"));

        // `SharedModel` referenced in `let model: SharedModel`.
        assert!(refs.iter().any(|r| {
            r.source == "caller.swift"
                && r.spec == "SharedModel"
                && matches!(&r.destination, Destination::Local { path, .. } if path == "types.swift")
        }));
        // `globalFlag` referenced in `useFlag()` (outside `run(globalFlag:)`).
        assert!(refs.iter().any(|r| {
            r.source == "caller.swift"
                && r.spec == "globalFlag"
                && matches!(&r.destination, Destination::Local { path, .. } if path == "types.swift")
        }));
        // `SecretHelper` is private in `types.swift`, so never creates an edge.
        assert!(!refs.iter().any(|r| r.spec == "SecretHelper"));
        // `topLevelHelper` is shadowed by `Caller.topLevelHelper()`, so no edge.
        assert!(!refs.iter().any(|r| r.spec == "topLevelHelper"));
    }

    #[test]
    fn distinguishes_real_spm_manifest_from_regular_source_named_package_swift() {
        let spm = "// swift-tools-version:6.0\nimport PackageDescription\nlet package = Package(name: \"LeifCore\", targets: [])\n";
        let regular = "import CryptoKit\nimport Foundation\nstruct NativeBlockerPackage {}\n";
        assert!(Swift.is_manifest("Package.swift", spm));
        assert!(!Swift.is_manifest("Package.swift", regular));
        assert_eq!(Swift.declared(spm).as_deref(), Some("LeifCore"));
        assert_eq!(Swift.declared(regular), None);
    }

    #[test]
    fn malformed_swift_fails_closed() {
        let srcs = sources(&[("broken.swift", "struct Broken {\n    let x = \"unterminated\n}\n")]);
        let session = Session::default();
        let ctx = Context {
            session: &session,
            module_root: Path::new("/__zoning_swift_unit__"),
            package: "Sample",
            sources: &srcs,
        };
        assert!(Swift.references(&ctx).is_err());
    }
}
