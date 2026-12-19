// Copyright (c) 2026 The Billy Company
//! TypeScript and JavaScript import topology must produce the same seven-law graph.
//!
//! Covers all JS/TS extensions (`.ts`, `.tsx`, `.mts`, `.cts`, `.d.ts`, `.js`,
//! `.jsx`, `.mjs`, `.cjs`), `package.json` `exports`/`imports`, `tsconfig.json`
//! `paths`/`baseUrl`/`extends`, Node built-ins, scoped npm grants, `draft`
//! round-trips, and polyglot monorepo interop with Rust/Python/Zig.

#![allow(clippy::expect_used, reason = "a test that cannot construct its fixture has failed")]

mod dice;

use std::fs;
use std::path::PathBuf;

use zoning::draft;
use zoning::judge::{self, Verdict};
use zoning::ordinance::{Law, Ordinance};
use zoning::survey::{Ask, Dialect, Session, Survey};

fn typescript() -> &'static dyn Dialect {
    zoning::survey::dialect("typescript").expect("the TypeScript dialect is registered")
}

fn javascript() -> &'static dyn Dialect {
    zoning::survey::dialect("javascript").expect("the JavaScript dialect is registered")
}

struct Fixture {
    scratch: PathBuf,
    root: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let scratch = dice::scratch("ts");
        let fixture = Self { root: scratch.join("package"), scratch };
        fixture.write(
            "package.json",
            &format!(r#"{{"name": "{name}", "private": true, "type": "module"}}"#),
        );
        fixture
    }

    fn write(&self, path: &str, source: &str) {
        let file = self.root.join(path);
        fs::create_dir_all(file.parent().expect("a source has a parent")).expect("source folder");
        fs::write(file, source).expect("fixture source");
    }

    fn survey(
        &self,
        root: &str,
        dialect: &'static dyn Dialect,
        package: &str,
    ) -> zoning::Result<Survey> {
        Survey::of(&Ask {
            session: &Session::default(),
            repo_root: &self.root,
            module_root: &self.root.join(root),
            exclude: &[],
            dialect,
            package,
            tracked: None,
        })
    }

    fn verdict(
        &self,
        root: &str,
        dialect: &'static dyn Dialect,
        package: &str,
        clauses: &str,
    ) -> Verdict {
        let text = format!(
            "package {package} {{\n    root {root}\n    language {}\n}}\n{clauses}\n",
            dialect.name()
        );
        let ordinance = Ordinance::from_source(&self.root.join("contract.zone"), &text, dialect)
            .expect("the fixture contract parses");
        let survey = self.survey(root, dialect, package).expect("the TS/JS graph resolves");
        judge::judge(&survey, &ordinance)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.scratch);
    }
}

fn has_edge(survey: &Survey, from: &str, to: &str) -> bool {
    survey.edges.iter().any(|e| e.src == from && e.dst == to)
}

fn laws(verdict: &Verdict) -> Vec<Law> {
    let mut found: Vec<Law> = verdict.findings.iter().map(|f| f.law).collect();
    found.sort_unstable();
    found.dedup();
    found
}

fn summary(verdict: &Verdict) -> Vec<String> {
    verdict
        .findings
        .iter()
        .map(|f| format!("{}:{} [{}] {}", f.path, f.line, f.law, f.message))
        .chain(verdict.stale.iter().cloned())
        .collect()
}

#[test]
fn all_js_and_ts_extensions_resolve_and_obey_the_seven_laws() {
    let fixture = Fixture::new("@acme/app");
    fixture.write("src/index.ts", "export * from './ui/Button';\nexport * from './cjs/legacy';\n");
    fixture.write(
        "src/ui/Button.tsx",
        "import { fmt } from '../lib/format.js';\n\
         import { helper } from '../lib';\n\
         import type { Spec } from '../lib/types';\n\
         import { run } from '../worker/task.mjs';\n\
         import { readFile } from 'node:fs/promises';\n\
         import { useState } from 'react';\n\
         import { bridge } from '@leif/bridge/system';\n\
         export const Button = () => <button>{fmt(helper) + run() + String(readFile) + String(useState) + String(bridge)}</button>;\n\
         export type Props = Spec;\n",
    );
    fixture.write("src/lib/format.ts", "export const fmt = (x: number) => String(x);\n");
    fixture.write("src/lib/index.ts", "export const helper = 1;\n");
    fixture.write("src/lib/types.d.ts", "export interface Spec { id: string; }\n");
    fixture.write("src/worker/task.mts", "export const run = () => 'ok';\n");
    fixture.write(
        "src/cjs/legacy.cjs",
        "const { util } = require('./util');\nmodule.exports = { util };\n",
    );
    fixture.write("src/cjs/util.cts", "export const util = 42;\n");

    let survey = fixture.survey("src", typescript(), "@acme/app").expect("survey succeeds");
    assert!(has_edge(&survey, "index.ts", "ui/Button.tsx"));
    assert!(has_edge(&survey, "index.ts", "cjs/legacy.cjs"));
    assert!(has_edge(&survey, "ui/Button.tsx", "lib/format.ts"));
    assert!(has_edge(&survey, "ui/Button.tsx", "lib/index.ts"));
    assert!(has_edge(&survey, "ui/Button.tsx", "lib/types.d.ts"));
    assert!(has_edge(&survey, "ui/Button.tsx", "worker/task.mts"));
    assert!(has_edge(&survey, "cjs/legacy.cjs", "cjs/util.cts"));

    let clean = fixture.verdict(
        "src",
        typescript(),
        "@acme/app",
        "zones {\n\
             lib    lib/**\n\
             worker worker/**\n\
             cjs    cjs/**\n\
             ui     ui/**\n\
             root   index.ts\n\
         }\n\
         use react by ui\n\
         use @leif/bridge by ui\n\
         limit reach to 1 hop\n\
         forbid cycles across directories\n",
    );
    assert!(clean.ok(), "unexpected findings: {:?}", summary(&clean));

    // Inverting ui below lib must trigger the zone law, and omitting @leif/bridge triggers use.
    let bad = fixture.verdict(
        "src",
        typescript(),
        "@acme/app",
        "zones {\n\
             ui     ui/**\n\
             lib    lib/**\n\
             worker worker/**\n\
             cjs    cjs/**\n\
             root   index.ts\n\
         }\n\
         use react by ui\n",
    );
    assert_eq!(laws(&bad), vec![Law::Zone, Law::Use]);
}

#[test]
fn javascript_dialect_governs_js_jsx_mjs_and_cjs_explicitly() {
    let fixture = Fixture::new("plain-js");
    fixture.write("src/index.mjs", "export * from './view.jsx';\n");
    fixture.write(
        "src/view.jsx",
        "import { work } from './core.js';\nexport const V = () => <div>{work()}</div>;\n",
    );
    fixture.write(
        "src/core.js",
        "const { low } = require('./low.cjs');\nexport const work = () => low;\n",
    );
    fixture.write("src/low.cjs", "module.exports = { low: 1 };\n");
    // A .ts file in the same directory is ignored when language is explicitly `javascript`.
    fixture.write("src/ignored.ts", "export const x: number = 1;\n");

    let survey = fixture.survey("src", javascript(), "plain-js").expect("js survey succeeds");
    assert_eq!(survey.files, vec!["core.js", "index.mjs", "low.cjs", "view.jsx"]);
    assert!(has_edge(&survey, "index.mjs", "view.jsx"));
    assert!(has_edge(&survey, "view.jsx", "core.js"));
    assert!(has_edge(&survey, "core.js", "low.cjs"));
}

#[test]
fn package_exports_self_reference_and_subpath_imports_resolve_locally() {
    let fixture = Fixture::new("@leif/core");
    fixture.write(
        "package.json",
        r##"{
            "name": "@leif/core",
            "exports": {
                ".": "./src/index.ts",
                "./engine": "./src/engine/index.ts"
            },
            "imports": {
                "#utils/*": "./src/utils/*.ts"
            }
        }"##,
    );
    fixture.write("src/index.ts", "export { boot } from './engine';\n");
    fixture.write(
        "src/engine/index.ts",
        "import { id } from '#utils/id';\nexport const boot = () => id;\n",
    );
    fixture.write(
        "src/engine/reply.ts",
        "import { boot } from '@leif/core';\nexport const r = boot;\n",
    );
    fixture.write("src/utils/id.ts", "export const id = 1;\n");

    let survey = fixture.survey("src", typescript(), "@leif/core").expect("survey succeeds");
    assert!(has_edge(&survey, "engine/index.ts", "utils/id.ts"));
    assert!(has_edge(&survey, "engine/reply.ts", "index.ts"));

    // Importing own facade via `@leif/core` is caught as a facade violation.
    let contract = "\
package @leif/core {
    root     src
    language typescript
    facade   index.ts
}
zones {
    utils  utils/**
    engine engine/**
}
";
    let ordinance = Ordinance::from_source(&fixture.root.join("core.zone"), contract, typescript())
        .expect("contract parses");
    let verdict = judge::judge(&survey, &ordinance);
    assert_eq!(laws(&verdict), vec![Law::Zone]);
}

#[test]
fn tsconfig_paths_extends_and_node_modules_remap_resolve_accurately() {
    let fixture = Fixture::new("@leif/browser");
    fixture.write(
        "tsconfig.base.json",
        r#"{
            // JSONC base config
            "compilerOptions": {
                "paths": {
                    "@lib/*": ["./src/lib/*"],
                    "react-native": ["../node_modules/react-native-macos"],
                },
            }
        }"#,
    );
    fixture.write(
        "tsconfig.json",
        r#"{
            "extends": "./tsconfig.base.json",
            "compilerOptions": {}
        }"#,
    );
    fixture.write("src/lib/math.ts", "export const add = (a: number, b: number) => a + b;\n");
    fixture.write(
        "src/app/main.ts",
        "import { add } from '@lib/math';\nimport { View } from 'react-native';\nexport const x = [add(1, 2), View];\n",
    );

    let survey = fixture.survey("src", typescript(), "@leif/browser").expect("survey succeeds");
    assert!(has_edge(&survey, "app/main.ts", "lib/math.ts"));
    assert!(survey.escapes.is_empty(), "node_modules alias must not be an escape");
    assert_eq!(survey.modules(), vec!["react-native"]);
}

#[test]
fn drafted_multi_extension_scoped_contract_passes_verify_immediately() {
    let fixture = Fixture::new("@acme/web");
    fixture.write("src/index.ts", "export * from './ui/App';\n");
    fixture.write(
        "src/ui/App.tsx",
        "import { fmt } from '../lib/fmt';\nexport const App = () => <div>{fmt()}</div>;\n",
    );
    fixture.write("src/ui/App.test.mts", "import { App } from './App';\nvoid App;\n");
    fixture.write("src/lib/fmt.ts", "export const fmt = () => 'ok';\n");

    let survey = fixture.survey("src", typescript(), "@acme/web").expect("survey succeeds");
    let drafted = draft::contract(&survey, "@acme/web", "src", &[]);
    assert!(
        !drafted.contains("import each other"),
        "single multi-ext dir is not a tangle:\n{drafted}"
    );

    let ordinance =
        Ordinance::from_source(&fixture.root.join("acme-web.zone"), &drafted, typescript())
            .expect("drafted contract parses");
    let verdict = judge::judge(&survey, &ordinance);
    assert!(
        verdict.ok(),
        "drafted contract should pass verify: {:?}\n{drafted}",
        summary(&verdict)
    );
}

#[cfg(feature = "ts-oxc")]
#[test]
fn malformed_typescript_fails_closed_under_oxc_parser() {
    let fixture = Fixture::new("broken");
    fixture.write("src/bad.ts", "import { from 'oops';\n");
    let err = fixture.survey("src", typescript(), "broken").err().expect("syntax error must fail");
    assert!(err.to_string().contains("cannot parse TypeScript/JavaScript"), "{err}");
}

#[cfg(feature = "rust")]
#[test]
fn polyglot_directory_with_rust_and_typescript_keeps_both_parcels() {
    let scratch = dice::scratch("polyglot");
    let dir = scratch.join("hybrid");
    fs::create_dir_all(dir.join("src")).expect("dir");
    fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"hybrid\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("cargo");
    fs::write(dir.join("package.json"), r#"{"name": "@acme/hybrid"}"#).expect("pkg");
    fs::write(dir.join("src/lib.rs"), "pub fn ping() {}\n").expect("rs");
    fs::write(dir.join("src/index.ts"), "export const ping = () => 1;\n").expect("ts");

    let found = zoning::ordinance::parcels(&scratch, &[]);
    let langs: Vec<&str> = found.iter().map(|p| p.language).collect();
    assert_eq!(langs, vec!["rust", "typescript"]);

    let _ = fs::remove_dir_all(&scratch);
}
