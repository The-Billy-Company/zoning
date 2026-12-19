// Copyright (c) 2026 The Billy Company
//! Full TypeScript and JavaScript AST extraction backed by OXC.
//!
//! Parses every governed `.ts`, `.tsx`, `.mts`, `.cts`, `.d.ts`, `.js`, `.jsx`,
//! `.mjs`, and `.cjs` file with `oxc_parser` and walks the AST to collect every
//! static import, re-export, `import = require(...)`, dynamic `import("...")`,
//! TypeScript `import("...")` type query, and `CommonJS` `require("...")` /
//! `require.resolve("...")`.
//!
//! Syntax errors fail closed so malformed source never produces a clean partial graph.

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, CallExpression, ExportAllDeclaration, ExportNamedDeclaration, Expression,
    ImportDeclaration, ImportExpression, MemberExpression, TSImportEqualsDeclaration, TSImportType,
    TSModuleReference, TSType,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::SourceType;

use super::parse::{Spec, SpecKind};
use crate::Result;

pub(super) fn extract(path: &str, source: &str) -> Result<Vec<Spec>> {
    let source_type = source_type_for(path);
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, source_type).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        let first = parsed
            .errors
            .first()
            .map_or_else(|| "syntax error".to_owned(), ToString::to_string);
        return Err(format!(
            "{path}: cannot parse TypeScript/JavaScript source: {first}; fix the syntax error before judging"
        )
        .into());
    }
    let mut visitor = Collector { specs: Vec::new() };
    visitor.visit_program(&parsed.program);
    Ok(visitor.specs)
}

fn source_type_for(path: &str) -> SourceType {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".d.ts") || lower.ends_with(".d.mts") || lower.ends_with(".d.cts") {
        return SourceType::d_ts();
    }
    match std::path::Path::new(&lower).extension().and_then(|e| e.to_str()) {
        Some("tsx") => SourceType::tsx(),
        Some("ts" | "mts" | "cts") => SourceType::ts(),
        Some("jsx") => SourceType::jsx(),
        Some("mjs") => SourceType::mjs(),
        Some("cjs") => SourceType::cjs(),
        _ => SourceType::unambiguous(),
    }
}

struct Collector {
    specs: Vec<Spec>,
}

impl Collector {
    fn push(&mut self, offset: u32, specifier: &str, kind: SpecKind) {
        self.specs.push(Spec { offset: offset as usize, specifier: specifier.to_owned(), kind });
    }
}

impl<'a> Visit<'a> for Collector {
    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        self.push(it.span.start, it.source.value.as_str(), SpecKind::Module);
        walk::walk_import_declaration(self, it);
    }

    fn visit_export_named_declaration(&mut self, it: &ExportNamedDeclaration<'a>) {
        if let Some(source) = &it.source {
            self.push(it.span.start, source.value.as_str(), SpecKind::Module);
        }
        walk::walk_export_named_declaration(self, it);
    }

    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        self.push(it.span.start, it.source.value.as_str(), SpecKind::Module);
        walk::walk_export_all_declaration(self, it);
    }

    fn visit_ts_import_equals_declaration(&mut self, it: &TSImportEqualsDeclaration<'a>) {
        if let TSModuleReference::ExternalModuleReference(ext) = &it.module_reference {
            self.push(it.span.start, ext.expression.value.as_str(), SpecKind::Module);
        }
        walk::walk_ts_import_equals_declaration(self, it);
    }

    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        if let Some(spec) = static_string(&it.source) {
            self.push(it.span.start, spec, SpecKind::Module);
        }
        walk::walk_import_expression(self, it);
    }

    fn visit_ts_import_type(&mut self, it: &TSImportType<'a>) {
        if let TSType::TSLiteralType(lit) = &it.argument
            && let oxc_ast::ast::TSLiteral::StringLiteral(s) = &lit.literal
        {
            self.push(it.span.start, s.value.as_str(), SpecKind::Module);
        }
        walk::walk_ts_import_type(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if is_require_callee(&it.callee)
            && let Some(first) = it.arguments.first()
            && let Some(spec) = argument_string(first)
        {
            self.push(it.span.start, spec, SpecKind::Module);
        }
        walk::walk_call_expression(self, it);
    }
}

fn is_require_callee(callee: &Expression<'_>) -> bool {
    match callee {
        Expression::Identifier(ident) => ident.name == "require",
        Expression::StaticMemberExpression(member) => {
            matches!(&member.object, Expression::Identifier(id) if id.name == "require")
                && member.property.name == "resolve"
        }
        _ => {
            if let Some(MemberExpression::StaticMemberExpression(member)) =
                callee.as_member_expression()
            {
                matches!(&member.object, Expression::Identifier(id) if id.name == "require")
                    && member.property.name == "resolve"
            } else {
                false
            }
        }
    }
}

fn argument_string<'a>(arg: &'a Argument<'a>) -> Option<&'a str> {
    arg.as_expression().and_then(static_string)
}

fn static_string<'a>(expr: &'a Expression<'a>) -> Option<&'a str> {
    match expr {
        Expression::StringLiteral(s) => Some(s.value.as_str()),
        Expression::TemplateLiteral(t) if t.expressions.is_empty() && t.quasis.len() == 1 => {
            t.quasis[0].value.cooked.as_ref().map(oxc_span::Atom::as_str)
        }
        _ => None,
    }
}
