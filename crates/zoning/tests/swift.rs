// Copyright (c) 2026 The Billy Company
//! Integration tests for the Swift dialect, `SwiftPM`/`CocoaPods` boundaries, and polyglot interop.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "integration tests assert fixture setup"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use zoning::draft;
use zoning::judge;
use zoning::ordinance::{self, Law, Ordinance};
use zoning::survey::{self, Ask, Destination, Session, Survey};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch(name: &str) -> PathBuf {
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("zoning-swift-test-{}-{name}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(&path, content).expect("write fixture file");
}

fn verify(root: &Path, zone_rel: &str) -> judge::Verdict {
    let swift = survey::dialect("swift").expect("swift dialect registered");
    let contract = Ordinance::read(&root.join(zone_rel), swift).expect("parse contract");
    let session = Session::default();
    let survey = Survey::of(&Ask {
        session: &session,
        repo_root: root,
        module_root: &contract.module_root,
        exclude: &contract.exclude,
        dialect: contract.dialect,
        package: &contract.package,
        tracked: None,
    })
    .expect("survey swift package");
    judge::judge(&survey, &contract)
}

#[test]
fn enforces_zones_seals_keeps_uses_and_cycles_on_swift() {
    let dir = scratch("laws");
    write(
        &dir,
        "Package.swift",
        "// swift-tools-version:6.0\n\
         import PackageDescription\n\
         let package = Package(name: \"AppKitDemo\", targets: [.target(name: \"AppKitDemo\", path: \"Sources\")])\n",
    );
    write(
        &dir,
        "Sources/Core/Model.swift",
        "import Foundation\n\
         import Swift\n\
         public struct Record {\n\
             let title: String\n\
         }\n",
    );
    write(
        &dir,
        "Sources/Storage/Store.swift",
        "import Foundation\n\
         struct Store {\n\
             private let engine = StoreEngine()\n\
             func load() -> Record { engine.read() }\n\
         }\n",
    );
    write(
        &dir,
        "Sources/Storage/StoreEngine.swift",
        "struct StoreEngine {\n\
             func read() -> Record { Record(title: \"ok\") }\n\
         }\n",
    );
    write(
        &dir,
        "Sources/UI/View.swift",
        "import AppKit\n\
         struct MainView {\n\
             let store: Store\n\
             let badInternal: StoreEngine\n\
         }\n",
    );
    write(
        &dir,
        "component.zone",
        "package AppKitDemo {\n\
             root     Sources\n\
             language swift\n\
         }\n\
         zones {\n\
             core     Core/**\n\
             storage  Storage/**\n\
             ui       UI/**\n\
         }\n\
         seal Storage through Store.swift\n\
         keep Core/** to Storage/**\n\
         use Foundation by core storage\n\
         use AppKit by ui\n\
         forbid cycles across directories\n",
    );

    let verdict = verify(&dir, "component.zone");
    assert!(!verdict.ok());
    assert!(
        verdict
            .findings
            .iter()
            .any(|f| f.law == Law::Seal && Path::new(&f.path).ends_with("UI/View.swift")),
        "expected seal violation for UI/View.swift reaching Storage/StoreEngine.swift, got: {:?}",
        verdict.findings.iter().map(|f| (&f.law, &f.path, &f.message)).collect::<Vec<_>>()
    );

    // Fix the seal breach: UI only uses Store.swift, not StoreEngine.swift.
    write(
        &dir,
        "Sources/UI/View.swift",
        "import AppKit\n\
         struct MainView {\n\
             let store: Store\n\
         }\n",
    );
    let clean = verify(&dir, "component.zone");
    assert!(
        clean.ok(),
        "expected clean verdict after fixing seal breach, got: {:?}",
        clean.findings.iter().map(|f| (&f.law, &f.path, &f.message)).collect::<Vec<_>>()
    );

    // Introduce a zone violation (Core referencing UI) and a cycle across directories.
    write(
        &dir,
        "Sources/Core/Model.swift",
        "import Foundation\n\
         public struct Record {\n\
             let view: MainView?\n\
         }\n",
    );
    let bad = verify(&dir, "component.zone");
    assert!(bad.findings.iter().any(|f| f.law == Law::Zone));
    assert!(bad.findings.iter().any(|f| f.law == Law::Cycle));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn multi_target_spm_isolates_target_namespaces() {
    let dir = scratch("multi-target");
    write(
        &dir,
        "Package.swift",
        "// swift-tools-version:6.0\n\
         import PackageDescription\n\
         let package = Package(\n\
             name: \"Multi\",\n\
             targets: [\n\
                 .target(name: \"Alpha\", path: \"alpha\"),\n\
                 .target(name: \"Beta\", path: \"beta\"),\n\
                 .testTarget(name: \"AlphaTests\", dependencies: [\"Alpha\"], path: \"tests/alpha\"),\n\
             ]\n\
         )\n",
    );
    // Both Alpha and Beta define `SharedName`, and Beta references `SharedName` —
    // they must NOT link across SPM targets.
    write(&dir, "alpha/Core.swift", "public struct SharedName {}\n");
    write(&dir, "beta/Use.swift", "struct BetaThing { let x: SharedName }\n");
    write(
        &dir,
        "tests/alpha/AlphaTests.swift",
        "@testable import Alpha\n\
         struct Suite { let a: SharedName }\n",
    );

    let swift = survey::dialect("swift").expect("swift dialect");
    let session = Session::default();
    let survey = Survey::of(&Ask {
        session: &session,
        repo_root: &dir,
        module_root: &dir,
        exclude: &[],
        dialect: swift,
        package: "Multi",
        tracked: None,
    })
    .expect("survey multi-target package");

    assert!(
        !survey.edges.iter().any(|e| e.src == "beta/Use.swift" && e.dst == "alpha/Core.swift"),
        "Beta must not resolve Alpha's internal symbols without sharing a target"
    );
    assert!(
        !survey
            .edges
            .iter()
            .any(|e| e.src == "tests/alpha/AlphaTests.swift" && e.dst == "alpha/Core.swift"),
        "AlphaTests must not treat Alpha as an intra-module local edge"
    );
    assert!(
        survey.outside.iter().any(|o| o.src == "tests/alpha/AlphaTests.swift" && o.spec == "Alpha"),
        "AlphaTests `@testable import Alpha` must be an outside dependency on `Alpha`"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn podspec_and_regular_source_named_package_swift_behave_cleanly() {
    let dir = scratch("podspec");
    write(
        &dir,
        "Package.swift",
        "// swift-tools-version:6.0\n\
         import PackageDescription\n\
         let package = Package(name: \"RootSPM\", targets: [.target(name: \"Log\", path: \"log\")])\n",
    );
    write(&dir, "log/Log.swift", "public struct Logger {}\n");
    write(
        &dir,
        "engine/LeifCore.podspec",
        "Pod::Spec.new do |s|\n\
           s.name = 'LeifCore'\n\
           s.source_files = '**/*.swift'\n\
         end\n",
    );
    write(
        &dir,
        "engine/Native/Package.swift",
        "import Foundation\n\
         struct NativeBlockerPackage {}\n",
    );
    write(
        &dir,
        "engine/Native/Service.swift",
        "import Foundation\n\
         struct Service { let pkg: NativeBlockerPackage }\n",
    );

    let parcels = ordinance::parcels(&dir, &[]);
    let dirs: Vec<(&str, &str)> = parcels.iter().map(|p| (p.dir.as_str(), p.language)).collect();
    assert_eq!(dirs, vec![(".", "swift"), ("engine", "swift")]);
    assert!(
        !parcels.iter().any(|p| p.dir == "engine/Native"),
        "regular Swift source file named Package.swift must not be detected as a package manifest"
    );

    // Surveying `engine/` must include `Native/Package.swift` as a real source file.
    let swift = survey::dialect("swift").expect("swift dialect");
    let session = Session::default();
    let survey = Survey::of(&Ask {
        session: &session,
        repo_root: &dir,
        module_root: &dir.join("engine"),
        exclude: &[],
        dialect: swift,
        package: "LeifCore",
        tracked: None,
    })
    .expect("survey engine pod");

    assert!(survey.files.contains(&"Native/Package.swift".to_owned()));
    assert!(
        survey
            .edges
            .iter()
            .any(|e| { e.src == "Native/Service.swift" && e.dst == "Native/Package.swift" })
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn swift_extensions_property_wrappers_macros_and_module_qualification() {
    let dir = scratch("swift-features");
    write(
        &dir,
        "Core/Types.swift",
        "struct PageTab {}\n\
         @propertyWrapper struct Clamped { var wrappedValue: Int }\n\
         macro stringify<T>(_ value: T) -> (T, String)\n",
    );
    write(
        &dir,
        "Features/PageTab+Events.swift",
        "extension PageTab {\n\
             @Clamped var count: Int\n\
             func debug() { _ = #stringify(count); _ = Demo.PageTab() }\n\
         }\n",
    );

    let swift = survey::dialect("swift").expect("swift dialect");
    let session = Session::default();
    let survey = Survey::of(&Ask {
        session: &session,
        repo_root: &dir,
        module_root: &dir,
        exclude: &[],
        dialect: swift,
        package: "Demo",
        tracked: None,
    })
    .expect("survey swift features");

    let specs: Vec<&str> = survey
        .edges
        .iter()
        .filter(|e| e.src == "Features/PageTab+Events.swift" && e.dst == "Core/Types.swift")
        .map(|e| e.spec.as_str())
        .collect();
    assert!(specs.contains(&"PageTab"), "extension must reference primary type: {specs:?}");
    assert!(specs.contains(&"Clamped"), "@propertyWrapper must reference wrapper type: {specs:?}");
    assert!(specs.contains(&"stringify"), "#macro must reference macro decl: {specs:?}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn draft_produces_a_valid_green_swift_contract() {
    let dir = scratch("draft");
    write(&dir, "Models/Item.swift", "import Foundation\nstruct Item { let id: UUID }\n");
    write(
        &dir,
        "Services/ItemService.swift",
        "import Foundation\nstruct ItemService { func fetch() -> Item { Item(id: UUID()) } }\n",
    );

    let swift = survey::dialect("swift").expect("swift dialect");
    let session = Session::default();
    let survey = Survey::of(&Ask {
        session: &session,
        repo_root: &dir,
        module_root: &dir,
        exclude: &[],
        dialect: swift,
        package: "Items",
        tracked: None,
    })
    .expect("survey");

    let text = draft::contract(&survey, "Items", ".", &[]);
    write(&dir, "Items.zone", &text);

    let verdict = verify(&dir, "Items.zone");
    assert!(
        verdict.ok(),
        "drafted Swift contract must verify green:\n{text}\nfindings: {:?}",
        verdict.findings.iter().map(|f| &f.message).collect::<Vec<_>>()
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn polyglot_monorepo_interop_rust_typescript_and_swift() {
    let dir = scratch("polyglot");
    write(
        &dir,
        "charter.zone",
        "workspace {\n\
             member   host bridge macos\n\
             root     .\n\
             limit    reach to 1 hop\n\
         }\n",
    );

    // Rust member
    write(
        &dir,
        "host/Cargo.toml",
        "[package]\nname = \"host\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    write(&dir, "host/src/lib.rs", "pub mod core;\npub fn boot() { core::init(); }\n");
    write(&dir, "host/src/core.rs", "pub fn init() {}\n");
    write(
        &dir,
        "host/component.zone",
        "package host {\n\
             root     src\n\
             language rust\n\
             facade   lib.rs\n\
         }\n\
         zones {\n\
             core  core.rs\n\
         }\n",
    );

    // TypeScript member
    write(&dir, "bridge/package.json", "{ \"name\": \"@acme/bridge\" }\n");
    write(&dir, "bridge/src/types.ts", "export interface Call { id: string }\n");
    write(
        &dir,
        "bridge/src/index.ts",
        "import type { Call } from './types';\nexport const make = (id: string): Call => ({ id });\n",
    );
    write(
        &dir,
        "bridge/component.zone",
        "package @acme/bridge {\n\
             root     src\n\
             language typescript\n\
             facade   index.ts\n\
         }\n\
         zones {\n\
             types  types.ts\n\
         }\n",
    );

    // Swift member
    write(&dir, "macos/LeifMac.podspec", "Pod::Spec.new do |s|\n  s.name = 'LeifMac'\nend\n");
    write(&dir, "macos/Core/Kernel.swift", "import Foundation\nstruct Kernel {}\n");
    write(&dir, "macos/UI/Window.swift", "import AppKit\nstruct Window { let kernel: Kernel }\n");
    write(
        &dir,
        "macos/component.zone",
        "package LeifMac {\n\
             language swift\n\
         }\n\
         zones {\n\
             core  Core/**\n\
             ui    UI/**\n\
         }\n\
         use Foundation by core\n\
         use AppKit by ui\n",
    );

    let parcels = ordinance::parcels(&dir, &[]);
    let languages: Vec<(&str, &str)> =
        parcels.iter().map(|p| (p.dir.as_str(), p.language)).collect();
    assert_eq!(languages, vec![("bridge", "typescript"), ("host", "rust"), ("macos", "swift")]);

    let contracts = ordinance::discover(&dir, &[]);
    assert_eq!(contracts.len(), 3);

    let fallback = survey::dialect("zig").expect("zig fallback");
    let session = Session::default();
    for path in &contracts {
        let contract = Ordinance::read(path, fallback).expect("read polyglot member contract");
        let survey = Survey::of(&Ask {
            session: &session,
            repo_root: &dir,
            module_root: &contract.module_root,
            exclude: &contract.exclude,
            dialect: contract.dialect,
            package: &contract.package,
            tracked: None,
        })
        .expect("survey polyglot member");
        let verdict = judge::judge(&survey, &contract);
        assert!(
            verdict.ok(),
            "polyglot member `{}` failed: {:?}",
            contract.package,
            verdict.findings.iter().map(|f| &f.message).collect::<Vec<_>>()
        );
    }

    // Verify Destination::Outside vs Destination::Local on the Swift member directly.
    let swift = survey::dialect("swift").expect("swift dialect");
    let macos_sources = vec![
        survey::Source {
            path: "Core/Kernel.swift".to_owned(),
            text: "import Foundation\nstruct Kernel {}\n".to_owned(),
        },
        survey::Source {
            path: "UI/Window.swift".to_owned(),
            text: "import AppKit\nstruct Window { let kernel: Kernel }\n".to_owned(),
        },
    ];
    let refs = swift
        .references(&survey::Context {
            session: &session,
            module_root: &dir.join("macos"),
            package: "LeifMac",
            sources: &macos_sources,
        })
        .expect("swift refs");
    assert!(refs.iter().any(|r| {
        r.source == "UI/Window.swift"
            && matches!(&r.destination, Destination::Local { path, hops: 0 } if path == "Core/Kernel.swift")
    }));
    assert!(refs.iter().any(|r| {
        r.source == "UI/Window.swift"
            && matches!(&r.destination, Destination::Outside(m) if m == "AppKit")
    }));

    let _ = fs::remove_dir_all(&dir);
}
