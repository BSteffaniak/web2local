#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! JavaScript and TypeScript AST parsing using SWC for web2local.
//!
//! Provides utilities for parsing JS/TS/JSX/TSX files and extracting
//! import/export information for dependency analysis.

use std::collections::BTreeSet;
use std::path::Path;

use swc_common::sync::Lrc;
use swc_common::{FileName, SourceMap, errors::Handler, input::StringInput};
use swc_ecma_ast::{
    CallExpr, Callee, EsVersion, ExportAll, ExportDecl, ExportDefaultDecl, ExportDefaultExpr,
    ExportNamedSpecifier, ExportSpecifier, Expr, ImportDecl, ImportSpecifier, Lit, MemberExpr,
    MemberProp, Module, ModuleDecl, ModuleItem, NamedExport,
};
use swc_ecma_parser::{EsSyntax, Parser, Syntax, TsSyntax, lexer::Lexer};
use swc_ecma_visit::{Visit, VisitWith};

/// Converts a WTF-8 atom (from string literals) to a String (lossy conversion for non-UTF8).
fn wtf8_to_string<T: std::ops::Deref<Target = hstr::wtf8::Wtf8>>(atom: &T) -> String {
    atom.to_string_lossy().into_owned()
}

/// Converts a regular atom (from identifiers) to a String.
fn atom_to_string<T: AsRef<str>>(atom: &T) -> String {
    atom.as_ref().to_string()
}

/// AST parsing errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Failed to parse the source file.
    #[error("Parse error: {0}")]
    Parse(String),

    /// Unsupported file type.
    #[error("Unsupported file type: {0}")]
    UnsupportedFileType(String),
}

/// Detected syntax type for a source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxType {
    /// JavaScript (.js)
    JavaScript,
    /// JavaScript with JSX (.jsx)
    JavaScriptJsx,
    /// TypeScript (.ts)
    TypeScript,
    /// TypeScript with JSX (.tsx)
    TypeScriptJsx,
}

impl SyntaxType {
    /// Detects the syntax type from a file path or extension.
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        Self::from_extension(ext)
    }

    /// Detects the syntax type from a file extension.
    #[must_use]
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_lowercase().as_str() {
            "js" | "mjs" | "cjs" => Some(Self::JavaScript),
            "jsx" => Some(Self::JavaScriptJsx),
            "ts" | "mts" | "cts" => Some(Self::TypeScript),
            "tsx" => Some(Self::TypeScriptJsx),
            _ => None,
        }
    }

    /// Converts to SWC's Syntax enum.
    #[must_use]
    pub fn to_swc_syntax(self) -> Syntax {
        match self {
            Self::JavaScript => Syntax::Es(EsSyntax {
                jsx: false,
                ..Default::default()
            }),
            Self::JavaScriptJsx => Syntax::Es(EsSyntax {
                jsx: true,
                ..Default::default()
            }),
            Self::TypeScript => Syntax::Typescript(TsSyntax {
                tsx: false,
                decorators: true,
                ..Default::default()
            }),
            Self::TypeScriptJsx => Syntax::Typescript(TsSyntax {
                tsx: true,
                decorators: true,
                ..Default::default()
            }),
        }
    }

    /// Returns whether this is a TypeScript syntax.
    #[must_use]
    pub const fn is_typescript(self) -> bool {
        matches!(self, Self::TypeScript | Self::TypeScriptJsx)
    }

    /// Returns whether this syntax supports JSX.
    #[must_use]
    pub const fn has_jsx(self) -> bool {
        matches!(self, Self::JavaScriptJsx | Self::TypeScriptJsx)
    }
}

/// Information about an import statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportInfo {
    /// The module source (e.g., "react", "./utils", "@scope/package").
    pub source: String,
    /// The imported specifiers.
    pub specifiers: Vec<ImportedItem>,
    /// Whether this is a type-only import (TypeScript).
    pub is_type_only: bool,
}

/// An imported item from an import statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportedItem {
    /// Default import: `import Foo from "..."`
    Default(String),
    /// Named import: `import { foo } from "..."` or `import { foo as bar } from "..."`
    Named {
        /// The original exported name.
        imported: String,
        /// The local binding name.
        local: String,
    },
    /// Namespace import: `import * as foo from "..."`
    Namespace(String),
}

/// Information about an export statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportInfo {
    /// The kind of export.
    pub kind: ExportKind,
    /// Whether this is a type-only export (TypeScript).
    pub is_type_only: bool,
}

/// The kind of export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportKind {
    /// `export default ...`
    Default,
    /// `export { foo, bar }`
    Named(Vec<String>),
    /// `export { foo, bar } from "..."`
    NamedFrom {
        /// Exported names.
        names: Vec<String>,
        /// Source module.
        source: String,
    },
    /// `export * from "..."`
    All {
        /// Source module.
        source: String,
    },
    /// `export const foo = ...` or `export function foo() {}`
    Declaration(Vec<String>),
}

/// Result of parsing a module.
#[derive(Debug, Clone, Default)]
pub struct ParsedModule {
    /// All import statements.
    pub imports: Vec<ImportInfo>,
    /// All export statements.
    pub exports: Vec<ExportInfo>,
    /// Dynamic import sources (from `import("...")` calls).
    pub dynamic_imports: BTreeSet<String>,
    /// Detected framework usage.
    pub frameworks: BTreeSet<Framework>,
}

/// Known frameworks that can be detected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Framework {
    /// React
    React,
    /// Preact
    Preact,
    /// Vue
    Vue,
    /// Solid
    Solid,
    /// Svelte
    Svelte,
    /// Angular
    Angular,
}

impl Framework {
    /// Detects frameworks from import sources.
    fn from_import_source(source: &str) -> Option<Self> {
        match source {
            "react" | "react-dom" | "react/jsx-runtime" | "react/jsx-dev-runtime" => {
                Some(Self::React)
            }
            "preact" | "preact/hooks" | "preact/compat" => Some(Self::Preact),
            "vue" | "@vue/runtime-core" | "@vue/runtime-dom" => Some(Self::Vue),
            "solid-js" | "solid-js/web" => Some(Self::Solid),
            "svelte" | "svelte/internal" => Some(Self::Svelte),
            s if s.starts_with("@angular/") => Some(Self::Angular),
            _ => None,
        }
    }
}

/// Parses a JavaScript or TypeScript source file.
///
/// # Errors
///
/// * If the syntax type cannot be determined
/// * If parsing fails
pub fn parse_module(source: &str, syntax_type: SyntaxType) -> Result<ParsedModule, Error> {
    let cm: Lrc<SourceMap> = Lrc::default();
    let fm = cm.new_source_file(
        Lrc::new(FileName::Custom("input".into())),
        source.to_string(),
    );

    let handler = Handler::with_emitter_writer(Box::new(std::io::sink()), Some(cm));

    let lexer = Lexer::new(
        syntax_type.to_swc_syntax(),
        EsVersion::latest(),
        StringInput::from(&*fm),
        None,
    );

    let mut parser = Parser::new_from(lexer);

    // Collect parse errors
    let mut errors = Vec::new();
    for e in parser.take_errors() {
        errors.push(format!("{e:?}"));
    }

    let module = parser.parse_module().map_err(|e| {
        e.into_diagnostic(&handler).emit();
        Error::Parse(format!("Failed to parse module: {errors:?}"))
    })?;

    Ok(extract_module_info(&module))
}

/// Parses source code with automatic syntax detection from filename.
///
/// # Errors
///
/// * If the file extension is not recognized
/// * If parsing fails
pub fn parse_file(source: &str, filename: &str) -> Result<ParsedModule, Error> {
    let path = Path::new(filename);
    let syntax_type = SyntaxType::from_path(path)
        .ok_or_else(|| Error::UnsupportedFileType(filename.to_string()))?;

    parse_module(source, syntax_type)
}

/// Extracts module information from a parsed AST.
fn extract_module_info(module: &Module) -> ParsedModule {
    let mut result = ParsedModule::default();

    // Extract imports and exports from module declarations
    for item in &module.body {
        if let ModuleItem::ModuleDecl(decl) = item {
            match decl {
                ModuleDecl::Import(import) => {
                    result.imports.push(extract_import(import));

                    // Detect frameworks
                    let source = wtf8_to_string(&import.src.value);
                    if let Some(framework) = Framework::from_import_source(&source) {
                        result.frameworks.insert(framework);
                    }
                }
                ModuleDecl::ExportDecl(export) => {
                    result.exports.push(extract_export_decl(export));
                }
                ModuleDecl::ExportDefaultDecl(export) => {
                    result.exports.push(extract_export_default_decl(export));
                }
                ModuleDecl::ExportDefaultExpr(export) => {
                    result.exports.push(extract_export_default_expr(export));
                }
                ModuleDecl::ExportNamed(export) => {
                    result.exports.push(extract_named_export(export));
                }
                ModuleDecl::ExportAll(export) => {
                    result.exports.push(extract_export_all(export));
                }
                ModuleDecl::TsImportEquals(_)
                | ModuleDecl::TsExportAssignment(_)
                | ModuleDecl::TsNamespaceExport(_) => {}
            }
        }
    }

    // Extract dynamic imports using visitor
    let mut dynamic_collector = DynamicImportCollector::default();
    module.visit_with(&mut dynamic_collector);
    result.dynamic_imports = dynamic_collector.sources;

    result
}

/// Extracts import information from an import declaration.
fn extract_import(import: &ImportDecl) -> ImportInfo {
    let specifiers = import
        .specifiers
        .iter()
        .map(|spec| match spec {
            ImportSpecifier::Named(named) => {
                let imported = named.imported.as_ref().map_or_else(
                    || atom_to_string(&named.local.sym),
                    |i| match i {
                        swc_ecma_ast::ModuleExportName::Ident(id) => atom_to_string(&id.sym),
                        swc_ecma_ast::ModuleExportName::Str(s) => wtf8_to_string(&s.value),
                    },
                );
                ImportedItem::Named {
                    imported,
                    local: atom_to_string(&named.local.sym),
                }
            }
            ImportSpecifier::Default(default) => {
                ImportedItem::Default(atom_to_string(&default.local.sym))
            }
            ImportSpecifier::Namespace(ns) => {
                ImportedItem::Namespace(atom_to_string(&ns.local.sym))
            }
        })
        .collect();

    ImportInfo {
        source: wtf8_to_string(&import.src.value),
        specifiers,
        is_type_only: import.type_only,
    }
}

/// Extracts export information from an export declaration.
fn extract_export_decl(export: &ExportDecl) -> ExportInfo {
    let names = match &export.decl {
        swc_ecma_ast::Decl::Class(c) => vec![atom_to_string(&c.ident.sym)],
        swc_ecma_ast::Decl::Fn(f) => vec![atom_to_string(&f.ident.sym)],
        swc_ecma_ast::Decl::Var(v) => v
            .decls
            .iter()
            .filter_map(|d| {
                if let swc_ecma_ast::Pat::Ident(id) = &d.name {
                    Some(atom_to_string(&id.sym))
                } else {
                    None
                }
            })
            .collect(),
        swc_ecma_ast::Decl::TsInterface(i) => vec![atom_to_string(&i.id.sym)],
        swc_ecma_ast::Decl::TsTypeAlias(t) => vec![atom_to_string(&t.id.sym)],
        swc_ecma_ast::Decl::TsEnum(e) => vec![atom_to_string(&e.id.sym)],
        swc_ecma_ast::Decl::TsModule(m) => {
            if let swc_ecma_ast::TsModuleName::Ident(id) = &m.id {
                vec![atom_to_string(&id.sym)]
            } else {
                vec![]
            }
        }
        swc_ecma_ast::Decl::Using(_) => vec![],
    };

    ExportInfo {
        kind: ExportKind::Declaration(names),
        is_type_only: false,
    }
}

/// Extracts export information from a default export declaration.
const fn extract_export_default_decl(_export: &ExportDefaultDecl) -> ExportInfo {
    ExportInfo {
        kind: ExportKind::Default,
        is_type_only: false,
    }
}

/// Extracts export information from a default export expression.
const fn extract_export_default_expr(_export: &ExportDefaultExpr) -> ExportInfo {
    ExportInfo {
        kind: ExportKind::Default,
        is_type_only: false,
    }
}

/// Extracts export information from a named export.
fn extract_named_export(export: &NamedExport) -> ExportInfo {
    let names: Vec<String> = export
        .specifiers
        .iter()
        .filter_map(|spec| {
            if let ExportSpecifier::Named(ExportNamedSpecifier { orig, .. }) = spec {
                Some(match orig {
                    swc_ecma_ast::ModuleExportName::Ident(id) => atom_to_string(&id.sym),
                    swc_ecma_ast::ModuleExportName::Str(s) => wtf8_to_string(&s.value),
                })
            } else {
                None
            }
        })
        .collect();

    let kind = if let Some(src) = &export.src {
        ExportKind::NamedFrom {
            names,
            source: wtf8_to_string(&src.value),
        }
    } else {
        ExportKind::Named(names)
    };

    ExportInfo {
        kind,
        is_type_only: export.type_only,
    }
}

/// Extracts export information from an export all declaration.
fn extract_export_all(export: &ExportAll) -> ExportInfo {
    ExportInfo {
        kind: ExportKind::All {
            source: wtf8_to_string(&export.src.value),
        },
        is_type_only: export.type_only,
    }
}

/// AST visitor that collects dynamic import sources.
#[derive(Default)]
struct DynamicImportCollector {
    sources: BTreeSet<String>,
}

impl Visit for DynamicImportCollector {
    fn visit_call_expr(&mut self, call: &CallExpr) {
        // Check for import("...") calls
        if let Callee::Import(_) = &call.callee
            && let Some(arg) = call.args.first()
            && let Expr::Lit(Lit::Str(s)) = &*arg.expr
        {
            self.sources.insert(wtf8_to_string(&s.value));
        }

        // Continue visiting children
        call.visit_children_with(self);
    }
}

/// Extracts CSS class names from member expressions like `styles.className`.
///
/// This is used for CSS module analysis.
#[must_use]
pub fn extract_css_class_usages(source: &str, variable_name: &str) -> BTreeSet<String> {
    let cm: Lrc<SourceMap> = Lrc::default();
    let fm = cm.new_source_file(
        Lrc::new(FileName::Custom("input".into())),
        source.to_string(),
    );

    let lexer = Lexer::new(
        SyntaxType::TypeScriptJsx.to_swc_syntax(),
        EsVersion::latest(),
        StringInput::from(&*fm),
        None,
    );

    let mut parser = Parser::new_from(lexer);
    let Ok(module) = parser.parse_module() else {
        return BTreeSet::new();
    };

    let mut collector = CssClassCollector {
        variable_name: variable_name.to_string(),
        class_names: BTreeSet::new(),
    };

    module.body.iter().for_each(|item| {
        item.visit_with(&mut collector);
    });

    collector.class_names
}

/// Visitor that collects CSS class name usages from member expressions.
struct CssClassCollector {
    variable_name: String,
    class_names: BTreeSet<String>,
}

impl Visit for CssClassCollector {
    fn visit_member_expr(&mut self, member: &MemberExpr) {
        // Check if this is accessing our target variable
        if let Expr::Ident(ident) = &*member.obj
            && atom_to_string(&ident.sym) == self.variable_name
        {
            match &member.prop {
                MemberProp::Ident(id) => {
                    self.class_names.insert(atom_to_string(&id.sym));
                }
                MemberProp::Computed(computed) => {
                    if let Expr::Lit(Lit::Str(s)) = &*computed.expr {
                        self.class_names.insert(wtf8_to_string(&s.value));
                    }
                }
                MemberProp::PrivateName(_) => {}
            }
        }

        // Continue visiting children
        member.visit_children_with(self);
    }
}

/// Returns all import sources from a parsed module (including dynamic imports).
#[must_use]
pub fn get_all_import_sources(module: &ParsedModule) -> BTreeSet<String> {
    let mut sources: BTreeSet<String> = module.imports.iter().map(|i| i.source.clone()).collect();
    sources.extend(module.dynamic_imports.iter().cloned());

    // Also include re-export sources
    for export in &module.exports {
        match &export.kind {
            ExportKind::NamedFrom { source, .. } | ExportKind::All { source } => {
                sources.insert(source.clone());
            }
            _ => {}
        }
    }

    sources
}

/// Categorizes an import source as external, relative, or alias.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportSourceKind {
    /// Relative import (starts with `.` or `..`)
    Relative,
    /// Absolute path import (starts with `/`)
    Absolute,
    /// Node.js built-in module
    BuiltIn,
    /// External package (from `node_modules`)
    External {
        /// The package name (e.g., "react", "@scope/package")
        package: String,
        /// The subpath if any (e.g., "/hooks" from "@scope/package/hooks")
        subpath: Option<String>,
    },
}

impl ImportSourceKind {
    /// Categorizes an import source string.
    #[must_use]
    pub fn from_source(source: &str) -> Self {
        if source.starts_with('.') {
            Self::Relative
        } else if source.starts_with('/') {
            Self::Absolute
        } else if is_node_builtin(source) {
            Self::BuiltIn
        } else {
            // External package
            let (package, subpath) = parse_package_name(source);
            Self::External {
                package,
                subpath: subpath.map(String::from),
            }
        }
    }
}

/// Parses a package name and optional subpath from an import source.
fn parse_package_name(source: &str) -> (String, Option<&str>) {
    if source.starts_with('@') {
        // Scoped package: @scope/package or @scope/package/subpath
        let parts: Vec<&str> = source.splitn(3, '/').collect();
        if parts.len() >= 2 {
            let package = format!("{}/{}", parts[0], parts[1]);
            let subpath = if parts.len() == 3 {
                Some(parts[2])
            } else {
                None
            };
            (package, subpath)
        } else {
            (source.to_string(), None)
        }
    } else {
        // Regular package: package or package/subpath
        let parts: Vec<&str> = source.splitn(2, '/').collect();
        if parts.len() == 2 {
            (parts[0].to_string(), Some(parts[1]))
        } else {
            (source.to_string(), None)
        }
    }
}

/// Checks if a module name is a Node.js built-in.
fn is_node_builtin(name: &str) -> bool {
    // Strip "node:" prefix if present
    let name = name.strip_prefix("node:").unwrap_or(name);

    matches!(
        name,
        "assert"
            | "async_hooks"
            | "buffer"
            | "child_process"
            | "cluster"
            | "console"
            | "constants"
            | "crypto"
            | "dgram"
            | "diagnostics_channel"
            | "dns"
            | "domain"
            | "events"
            | "fs"
            | "http"
            | "http2"
            | "https"
            | "inspector"
            | "module"
            | "net"
            | "os"
            | "path"
            | "perf_hooks"
            | "process"
            | "punycode"
            | "querystring"
            | "readline"
            | "repl"
            | "stream"
            | "string_decoder"
            | "sys"
            | "timers"
            | "tls"
            | "trace_events"
            | "tty"
            | "url"
            | "util"
            | "v8"
            | "vm"
            | "wasi"
            | "worker_threads"
            | "zlib"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_syntax_type_from_extension() {
        assert_eq!(
            SyntaxType::from_extension("js"),
            Some(SyntaxType::JavaScript)
        );
        assert_eq!(
            SyntaxType::from_extension("jsx"),
            Some(SyntaxType::JavaScriptJsx)
        );
        assert_eq!(
            SyntaxType::from_extension("ts"),
            Some(SyntaxType::TypeScript)
        );
        assert_eq!(
            SyntaxType::from_extension("tsx"),
            Some(SyntaxType::TypeScriptJsx)
        );
        assert_eq!(SyntaxType::from_extension("css"), None);
    }

    #[test]
    fn test_parse_imports() {
        let source = r"
            import React from 'react';
            import { useState, useEffect } from 'react';
            import * as utils from './utils';
            import type { SomeType } from './types';
        ";

        let module = parse_module(source, SyntaxType::TypeScript).unwrap();

        assert_eq!(module.imports.len(), 4);
        assert_eq!(module.imports[0].source, "react");
        assert_eq!(module.imports[1].source, "react");
        assert_eq!(module.imports[2].source, "./utils");
        assert!(module.imports[3].is_type_only);
    }

    #[test]
    fn test_parse_exports() {
        let source = r"
            export const foo = 1;
            export function bar() {}
            export default class MyClass {}
            export { a, b } from './other';
            export * from './all';
        ";

        let module = parse_module(source, SyntaxType::TypeScript).unwrap();

        assert_eq!(module.exports.len(), 5);
    }

    #[test]
    fn test_dynamic_imports() {
        let source = r"
            const module = await import('./dynamic');
            import('./another').then(m => m.default);
        ";

        let module = parse_module(source, SyntaxType::TypeScript).unwrap();

        assert!(module.dynamic_imports.contains("./dynamic"));
        assert!(module.dynamic_imports.contains("./another"));
    }

    #[test]
    fn test_framework_detection() {
        let source = r"
            import React from 'react';
            import { useState } from 'react';
        ";

        let module = parse_module(source, SyntaxType::TypeScript).unwrap();
        assert!(module.frameworks.contains(&Framework::React));
    }

    #[test]
    fn test_css_class_extraction() {
        let source = r"
            import styles from './Button.module.css';
            
            function Button() {
                return <div className={styles.container}>
                    <span className={styles['btn-text']}>Click</span>
                </div>;
            }
        ";

        let classes = extract_css_class_usages(source, "styles");
        assert!(classes.contains("container"));
        assert!(classes.contains("btn-text"));
    }

    #[test]
    fn test_import_source_kind() {
        assert_eq!(
            ImportSourceKind::from_source("./utils"),
            ImportSourceKind::Relative
        );
        assert_eq!(
            ImportSourceKind::from_source("../lib"),
            ImportSourceKind::Relative
        );
        assert_eq!(
            ImportSourceKind::from_source("/absolute/path"),
            ImportSourceKind::Absolute
        );
        assert_eq!(
            ImportSourceKind::from_source("fs"),
            ImportSourceKind::BuiltIn
        );
        assert_eq!(
            ImportSourceKind::from_source("node:fs"),
            ImportSourceKind::BuiltIn
        );

        match ImportSourceKind::from_source("react") {
            ImportSourceKind::External { package, subpath } => {
                assert_eq!(package, "react");
                assert_eq!(subpath, None);
            }
            _ => panic!("Expected External"),
        }

        match ImportSourceKind::from_source("react/jsx-runtime") {
            ImportSourceKind::External { package, subpath } => {
                assert_eq!(package, "react");
                assert_eq!(subpath, Some("jsx-runtime".to_string()));
            }
            _ => panic!("Expected External"),
        }

        match ImportSourceKind::from_source("@scope/package") {
            ImportSourceKind::External { package, subpath } => {
                assert_eq!(package, "@scope/package");
                assert_eq!(subpath, None);
            }
            _ => panic!("Expected External"),
        }

        match ImportSourceKind::from_source("@scope/package/sub/path") {
            ImportSourceKind::External { package, subpath } => {
                assert_eq!(package, "@scope/package");
                assert_eq!(subpath, Some("sub/path".to_string()));
            }
            _ => panic!("Expected External"),
        }
    }

    #[test]
    fn test_parse_jsx() {
        let source = r#"
            import React from 'react';
            
            export function App() {
                return <div className="app">Hello</div>;
            }
        "#;

        let module = parse_module(source, SyntaxType::TypeScriptJsx).unwrap();
        assert_eq!(module.imports.len(), 1);
        assert_eq!(module.exports.len(), 1);
    }
}
