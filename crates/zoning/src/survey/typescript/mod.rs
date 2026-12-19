// Copyright (c) 2026 The Billy Company
//! TypeScript and JavaScript — all JS/TS module flavours in one shared graph.
//!
//! Covers `.ts`, `.tsx`, `.mts`, `.cts`, `.d.ts`, `.js`, `.jsx`, `.mjs`, and `.cjs`.
//! Static imports, type-only imports, re-exports, `import = require(...)`, dynamic
//! `import("...")`, TypeScript `import("...")` type queries, `CommonJS` `require("...")`,
//! and triple-slash `/// <reference path="..." />` directives all feed the same
//! seven-law graph.
//!
//! Two parser backends are selectable via Cargo features:
//! - `ts-oxc` (default): full AST parsing via `oxc_parser`, failing closed on syntax errors.
//! - built-in zero-dependency lexer (when `ts-oxc` is disabled).

mod config;
mod parse;
#[cfg(any(not(feature = "ts-oxc"), test))]
mod parse_lex;
#[cfg(feature = "ts-oxc")]
mod parse_oxc;
mod resolve;

pub(crate) use config::Cache;

use crate::Result;
use crate::survey::{Context, Dialect, Reference};

/// The TypeScript dialect — governs `.ts`, `.tsx`, `.mts`, `.cts`, `.d.ts`, and JS files
/// in a `package.json` package.
pub(super) struct TypeScript;

/// The JavaScript dialect — governs `.js`, `.jsx`, `.mjs`, and `.cjs` files explicitly.
pub(super) struct JavaScript;

impl Dialect for TypeScript {
    fn name(&self) -> &'static str {
        "typescript"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"]
    }

    fn manifests(&self) -> &'static [&'static str] {
        &["package.json"]
    }

    fn declared(&self, manifest: &str) -> Option<String> {
        config::declared_name(manifest)
    }

    fn ambient(&self) -> &'static [&'static str] {
        NODE_BUILTINS
    }

    fn references(&self, context: &Context<'_>) -> Result<Vec<Reference>> {
        resolve::references(context)
    }

    fn escape_remedy(&self) -> &'static str {
        "keep TypeScript/JavaScript source inside the package; share another package through a declared package.json dependency"
    }
}

impl Dialect for JavaScript {
    fn name(&self) -> &'static str {
        "javascript"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["js", "jsx", "mjs", "cjs"]
    }

    fn manifests(&self) -> &'static [&'static str] {
        &[]
    }

    fn declared(&self, manifest: &str) -> Option<String> {
        config::declared_name(manifest)
    }

    fn ambient(&self) -> &'static [&'static str] {
        NODE_BUILTINS
    }

    fn references(&self, context: &Context<'_>) -> Result<Vec<Reference>> {
        resolve::references(context)
    }

    fn escape_remedy(&self) -> &'static str {
        "keep JavaScript source inside the package; share another package through a declared package.json dependency"
    }
}

/// Union of Node.js built-in module names (both bare and `node:`-prefixed) across
/// Node 18 through Node 26 so verdicts never depend on the local Node version.
#[rustfmt::skip]
const NODE_BUILTINS: &[&str] = &[
    "_http_agent", "_http_client", "_http_common", "_http_incoming", "_http_outgoing",
    "_http_server", "_stream_duplex", "_stream_passthrough", "_stream_readable",
    "_stream_transform", "_stream_wrap", "_stream_writable", "_tls_common", "_tls_wrap",
    "assert", "async_hooks", "buffer", "child_process", "cluster", "console", "constants",
    "crypto", "dgram", "diagnostics_channel", "dns", "domain", "events", "fs", "http",
    "http2", "https", "inspector", "module", "net", "os", "path", "perf_hooks", "process",
    "punycode", "querystring", "readline", "repl", "sea", "sqlite", "stream", "string_decoder",
    "sys", "test", "timers", "tls", "trace_events", "tty", "url", "util", "v8", "vm", "wasi",
    "worker_threads", "zlib",
    "node:_http_agent", "node:_http_client", "node:_http_common", "node:_http_incoming",
    "node:_http_outgoing", "node:_http_server", "node:_stream_duplex", "node:_stream_passthrough",
    "node:_stream_readable", "node:_stream_transform", "node:_stream_wrap",
    "node:_stream_writable", "node:_tls_common", "node:_tls_wrap",
    "node:assert", "node:async_hooks", "node:buffer", "node:child_process", "node:cluster",
    "node:console", "node:constants", "node:crypto", "node:dgram", "node:diagnostics_channel",
    "node:dns", "node:domain", "node:events", "node:fs", "node:http", "node:http2", "node:https",
    "node:inspector", "node:module", "node:net", "node:os", "node:path", "node:perf_hooks",
    "node:process", "node:punycode", "node:querystring", "node:readline", "node:repl",
    "node:sea", "node:sqlite", "node:stream", "node:string_decoder", "node:sys", "node:test",
    "node:timers", "node:tls", "node:trace_events", "node:tty", "node:url", "node:util",
    "node:v8", "node:vm", "node:wasi", "node:worker_threads", "node:zlib",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::survey::{Destination, Session, Source};
    use std::path::Path;

    fn sources(files: &[(&str, &str)]) -> Vec<Source> {
        files
            .iter()
            .map(|(path, text)| Source { path: (*path).to_owned(), text: (*text).to_owned() })
            .collect()
    }

    #[test]
    fn lexer_and_oxc_agree_on_all_import_and_export_forms() {
        let code = r#"
/// <reference path="./types.d.ts" />
import defaultExport from "./a";
import { x, type Y } from "./b.js";
import type { Z } from "../c";
import * as ns from "@leif/core/engine";
import "./side-effect";
export { foo } from "./reexport";
export * from "./star";
export type { Bar } from "./types";
import legacy = require("./legacy.cjs");
const dyn = import("./dynamic");
const cjs = require("./cjs-mod");
const resolved = require.resolve("./resolved");
type Q = import("./type-query").Thing;
// import fake from "./commented";
/* export * from "./block-commented"; */
const s = 'import nope from "./string"';
const tpl = `before ${require("./in-template")} after`;
const re = /import "not-real"/g;
const obj = { import: (x: string) => x, require: (x: string) => x };
obj.import("./not-a-module");
obj.require("./not-a-module");
"#;
        let mut lex_specs: Vec<String> = parse_lex::extract(code)
            .into_iter()
            .chain(parse::triple_slash_paths(code))
            .map(|s| s.specifier)
            .collect();
        lex_specs.sort();

        let expected = vec![
            "../c",
            "./a",
            "./b.js",
            "./cjs-mod",
            "./dynamic",
            "./in-template",
            "./legacy.cjs",
            "./reexport",
            "./resolved",
            "./side-effect",
            "./star",
            "./type-query",
            "./types",
            "./types.d.ts",
            "@leif/core/engine",
        ];
        assert_eq!(lex_specs, expected);

        #[cfg(feature = "ts-oxc")]
        {
            let mut oxc_specs: Vec<String> = parse::extract("sample.ts", code)
                .unwrap_or_else(|e| panic!("oxc failed: {e}"))
                .into_iter()
                .map(|s| s.specifier)
                .collect();
            oxc_specs.sort();
            assert_eq!(oxc_specs, expected);
        }
    }

    #[test]
    fn resolves_ts_js_extensions_indexes_and_escapes() {
        let sources = sources(&[
            ("index.ts", "export * from './ui/Button';\n"),
            (
                "ui/Button.tsx",
                "import { fmt } from '../lib/format.js';\n\
                 import { helper } from '../lib';\n\
                 import { bad } from '../../outside';\n\
                 import { readFile } from 'node:fs/promises';\n\
                 import { useState } from 'react';\n\
                 import { hostOf } from '@leif/core/engine';\n",
            ),
            ("lib/format.ts", "export const fmt = () => '';\n"),
            ("lib/index.ts", "export const helper = 1;\n"),
        ]);
        let session = Session::default();
        let context = Context {
            session: &session,
            module_root: Path::new("/__zoning_ts_unit__"),
            package: "@acme/ui",
            sources: &sources,
        };
        let refs = TypeScript
            .references(&context)
            .unwrap_or_else(|e| panic!("ts references failed: {e}"));

        assert!(refs.iter().any(|r| {
            r.source == "index.ts"
                && matches!(&r.destination, Destination::Local { path, hops: 0 } if path == "ui/Button.tsx")
        }));
        assert!(refs.iter().any(|r| {
            r.source == "ui/Button.tsx"
                && matches!(&r.destination, Destination::Local { path, hops: 1 } if path == "lib/format.ts")
        }));
        assert!(refs.iter().any(|r| {
            r.source == "ui/Button.tsx"
                && matches!(&r.destination, Destination::Local { path, hops: 1 } if path == "lib/index.ts")
        }));
        assert!(refs.iter().any(|r| {
            r.source == "ui/Button.tsx" && matches!(&r.destination, Destination::Escape)
        }));
        assert!(refs.iter().any(|r| {
            r.source == "ui/Button.tsx"
                && matches!(&r.destination, Destination::Outside(m) if m == "node:fs")
        }));
        assert!(refs.iter().any(|r| {
            r.source == "ui/Button.tsx"
                && matches!(&r.destination, Destination::Outside(m) if m == "react")
        }));
        assert!(refs.iter().any(|r| {
            r.source == "ui/Button.tsx"
                && matches!(&r.destination, Destination::Outside(m) if m == "@leif/core")
        }));
    }

    #[test]
    fn bare_parent_import_counts_hops() {
        let sources = sources(&[
            ("a/b/leaf.ts", "import { x } from '../..';\n"),
            ("index.ts", "export const x = 1;\n"),
        ]);
        let session = Session::default();
        let context = Context {
            session: &session,
            module_root: Path::new("/__zoning_ts_unit__"),
            package: "sample",
            sources: &sources,
        };
        let refs = TypeScript
            .references(&context)
            .unwrap_or_else(|e| panic!("ts references failed: {e}"));
        assert!(refs.iter().any(|r| {
            r.source == "a/b/leaf.ts"
                && matches!(&r.destination, Destination::Local { path, hops: 2 } if path == "index.ts")
        }));
    }
}
