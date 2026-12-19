TypeScript, JavaScript, and Swift packages can now declare and enforce import
boundaries in the same `.zone` language and seven laws as Zig, Python, and
Rust. TypeScript and JavaScript resolve static imports, type-only imports,
re-exports, CommonJS `require`, dynamic `import()`, `tsconfig.json` paths, and
`package.json` workspaces (defaulting to OXC AST parsing with a built-in lexer
fallback). Swift resolves cross-module `import` declarations alongside
intra-module top-level symbol references with lexical scope tracking, static
`Package.swift` multi-target partitioning, and `CocoaPods` `.podspec` package
boundaries so polyglot monorepos govern all languages together.
