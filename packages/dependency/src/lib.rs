#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! Dependency analysis and package.json/tsconfig.json generation for web2local.
//!
//! Analyzes extracted source files to detect:
//! - External npm package dependencies
//! - Internal/workspace packages
//! - Import aliases
//! - TypeScript path mappings

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use web2local_ast::{Framework, ImportSourceKind, SyntaxType, parse_file};
use web2local_sourcemap::ExtractedFile;

/// Dependency analysis errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// AST parsing error.
    #[error("AST parsing error: {0}")]
    Ast(#[from] web2local_ast::Error),

    /// JSON serialization error.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Version information for a dependency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionInfo {
    /// The detected version, if any.
    pub version: Option<String>,
    /// Where the version was detected from.
    pub source: VersionSource,
}

impl Default for VersionInfo {
    fn default() -> Self {
        Self {
            version: None,
            source: VersionSource::Unknown,
        }
    }
}

/// Where a version was detected from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VersionSource {
    /// Version is unknown.
    #[default]
    Unknown,
    /// Detected from lockfile path.
    LockfilePath,
    /// Detected from source map path.
    SourceMapPath,
    /// Detected from banner/license header.
    Banner,
    /// Detected from VERSION constant.
    VersionConstant,
    /// Detected via npm registry fingerprinting.
    Fingerprint,
    /// Inferred from peer dependency.
    PeerDependency,
    /// Fallback to latest from npm.
    NpmLatest,
}

/// Result of analyzing dependencies across all extracted files.
#[derive(Debug, Clone, Default)]
pub struct DependencyAnalysis {
    /// External packages detected (package name -> version info).
    pub external_packages: BTreeMap<String, VersionInfo>,
    /// Packages that appear to be workspace/internal packages.
    pub workspace_packages: BTreeSet<String>,
    /// Import aliases detected (alias -> actual package).
    pub import_aliases: BTreeMap<String, String>,
    /// TypeScript path mappings (alias pattern -> path pattern).
    pub path_mappings: BTreeMap<String, Vec<String>>,
    /// Detected frameworks.
    pub frameworks: BTreeSet<Framework>,
    /// Whether TypeScript is used.
    pub uses_typescript: bool,
    /// Whether JSX is used.
    pub uses_jsx: bool,
    /// Total files analyzed.
    pub files_analyzed: usize,
    /// Files that failed to parse.
    pub parse_errors: usize,
}

/// Analyzes dependencies from a list of extracted files.
///
/// # Errors
///
/// This function does not return errors; parse failures are counted
/// in the `parse_errors` field of the result.
#[must_use]
pub fn analyze_dependencies(files: &[ExtractedFile]) -> DependencyAnalysis {
    let mut result = DependencyAnalysis::default();
    let mut all_import_sources: BTreeSet<String> = BTreeSet::new();
    let mut internal_paths: BTreeSet<String> = BTreeSet::new();

    for file in files {
        let path = Path::new(&file.original_path);

        // Check if this is a TypeScript or JSX file
        if let Some(syntax) = SyntaxType::from_path(&file.path) {
            if syntax.is_typescript() {
                result.uses_typescript = true;
            }
            if syntax.has_jsx() {
                result.uses_jsx = true;
            }

            // Parse the file
            match parse_file(&file.content, &file.path.to_string_lossy()) {
                Ok(module) => {
                    result.files_analyzed += 1;

                    // Collect frameworks
                    result.frameworks.extend(module.frameworks.iter().copied());

                    // Collect all import sources
                    for import in &module.imports {
                        all_import_sources.insert(import.source.clone());
                    }

                    // Collect dynamic imports
                    all_import_sources.extend(module.dynamic_imports.iter().cloned());

                    // Collect re-export sources
                    for export in &module.exports {
                        match &export.kind {
                            web2local_ast::ExportKind::NamedFrom { source, .. }
                            | web2local_ast::ExportKind::All { source } => {
                                all_import_sources.insert(source.clone());
                            }
                            _ => {}
                        }
                    }
                }
                Err(_) => {
                    result.parse_errors += 1;
                }
            }
        }

        // Track internal paths for workspace package detection
        // Skip paths inside node_modules - those are vendored dependencies
        if let Some(parent) = path.parent() {
            let parent_str = parent.to_string_lossy().to_string();
            if !is_in_node_modules(&parent_str) {
                internal_paths.insert(parent_str);
            }
        }
    }

    // Categorize import sources
    for source in all_import_sources {
        match ImportSourceKind::from_source(&source) {
            ImportSourceKind::External { package, .. } => {
                result
                    .external_packages
                    .entry(package)
                    .or_insert_with(VersionInfo::default);
            }
            ImportSourceKind::Relative | ImportSourceKind::Absolute | ImportSourceKind::BuiltIn => {
                // These are internal imports or built-ins, not external packages
            }
        }
    }

    // Detect workspace packages (packages imported but also defined locally)
    for package in result.external_packages.keys() {
        // Check if there's a local directory that matches this package name
        let package_path = package.replace('@', "").replace('/', "-");
        for internal_path in &internal_paths {
            if internal_path.contains(&package_path)
                || internal_path.ends_with(&format!("/{package}"))
            {
                result.workspace_packages.insert(package.clone());
                break;
            }
        }
    }

    // Remove workspace packages from external packages
    for ws_pkg in &result.workspace_packages {
        result.external_packages.remove(ws_pkg);
    }

    // Generate TypeScript path mappings for workspace packages
    for ws_pkg in &result.workspace_packages {
        result.path_mappings.insert(
            format!("{ws_pkg}/*"),
            vec![format!("packages/{ws_pkg}/src/*")],
        );
        result
            .path_mappings
            .insert(ws_pkg.clone(), vec![format!("packages/{ws_pkg}/src/index")]);
    }

    result
}

/// Detected project type for configuration generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectType {
    /// Plain JavaScript project.
    JavaScript,
    /// TypeScript project.
    TypeScript,
    /// React project (JavaScript).
    React,
    /// React project (TypeScript).
    ReactTypeScript,
    /// Vue project.
    Vue,
    /// Solid project.
    Solid,
    /// Svelte project.
    Svelte,
    /// Angular project.
    Angular,
}

impl ProjectType {
    /// Detects the project type from dependency analysis.
    #[must_use]
    pub fn detect(analysis: &DependencyAnalysis) -> Self {
        // Check for specific frameworks
        if analysis.frameworks.contains(&Framework::Angular) {
            return Self::Angular;
        }
        if analysis.frameworks.contains(&Framework::Vue) {
            return Self::Vue;
        }
        if analysis.frameworks.contains(&Framework::Solid) {
            return Self::Solid;
        }
        if analysis.frameworks.contains(&Framework::Svelte) {
            return Self::Svelte;
        }
        if analysis.frameworks.contains(&Framework::React)
            || analysis.frameworks.contains(&Framework::Preact)
        {
            if analysis.uses_typescript {
                return Self::ReactTypeScript;
            }
            return Self::React;
        }

        // Default based on TypeScript usage
        if analysis.uses_typescript {
            Self::TypeScript
        } else {
            Self::JavaScript
        }
    }
}

/// Generates a package.json structure from dependency analysis.
#[must_use]
pub fn generate_package_json(analysis: &DependencyAnalysis, name: &str) -> serde_json::Value {
    let project_type = ProjectType::detect(analysis);

    let mut package = serde_json::json!({
        "name": name,
        "version": "0.0.0",
        "private": true,
        "type": "module"
    });

    // Add dependencies
    let mut dependencies = serde_json::Map::new();
    for (pkg, info) in &analysis.external_packages {
        let version = info.version.clone().unwrap_or_else(|| "*".to_string());
        dependencies.insert(pkg.clone(), serde_json::Value::String(version));
    }
    if !dependencies.is_empty() {
        package["dependencies"] = serde_json::Value::Object(dependencies);
    }

    // Add devDependencies based on project type
    let mut dev_dependencies = serde_json::Map::new();

    if analysis.uses_typescript {
        dev_dependencies.insert("typescript".to_string(), serde_json::json!("^5.0.0"));
    }

    match project_type {
        ProjectType::React | ProjectType::ReactTypeScript => {
            dev_dependencies.insert("@types/react".to_string(), serde_json::json!("^18.0.0"));
            dev_dependencies.insert("@types/react-dom".to_string(), serde_json::json!("^18.0.0"));
            dev_dependencies.insert("vite".to_string(), serde_json::json!("^5.0.0"));
            dev_dependencies.insert(
                "@vitejs/plugin-react".to_string(),
                serde_json::json!("^4.0.0"),
            );
        }
        ProjectType::Vue => {
            dev_dependencies.insert("vite".to_string(), serde_json::json!("^5.0.0"));
            dev_dependencies.insert(
                "@vitejs/plugin-vue".to_string(),
                serde_json::json!("^5.0.0"),
            );
        }
        ProjectType::Solid => {
            dev_dependencies.insert("vite".to_string(), serde_json::json!("^5.0.0"));
            dev_dependencies.insert("vite-plugin-solid".to_string(), serde_json::json!("^2.0.0"));
        }
        ProjectType::Svelte => {
            dev_dependencies.insert("vite".to_string(), serde_json::json!("^5.0.0"));
            dev_dependencies.insert(
                "@sveltejs/vite-plugin-svelte".to_string(),
                serde_json::json!("^3.0.0"),
            );
        }
        ProjectType::Angular => {
            // Angular uses its own build system
        }
        ProjectType::TypeScript | ProjectType::JavaScript => {
            dev_dependencies.insert("vite".to_string(), serde_json::json!("^5.0.0"));
        }
    }

    if !dev_dependencies.is_empty() {
        package["devDependencies"] = serde_json::Value::Object(dev_dependencies);
    }

    // Add scripts
    let mut scripts = serde_json::Map::new();
    scripts.insert("dev".to_string(), serde_json::json!("vite"));
    scripts.insert("build".to_string(), serde_json::json!("vite build"));
    scripts.insert("preview".to_string(), serde_json::json!("vite preview"));
    package["scripts"] = serde_json::Value::Object(scripts);

    package
}

/// tsconfig.json generation options.
#[derive(Debug, Clone, Default)]
pub struct TsConfigOptions {
    /// Base URL for path resolution.
    pub base_url: Option<String>,
    /// Additional paths to include.
    pub include: Vec<String>,
    /// Patterns to exclude.
    pub exclude: Vec<String>,
}

/// Generates a tsconfig.json structure from dependency analysis.
#[must_use]
pub fn generate_tsconfig(
    analysis: &DependencyAnalysis,
    options: &TsConfigOptions,
) -> serde_json::Value {
    let project_type = ProjectType::detect(analysis);

    let mut compiler_options = serde_json::json!({
        "target": "ES2022",
        "module": "ESNext",
        "moduleResolution": "bundler",
        "strict": true,
        "esModuleInterop": true,
        "skipLibCheck": true,
        "forceConsistentCasingInFileNames": true,
        "resolveJsonModule": true,
        "isolatedModules": true,
        "noEmit": true
    });

    // Add JSX configuration
    match project_type {
        ProjectType::React | ProjectType::ReactTypeScript => {
            compiler_options["jsx"] = serde_json::json!("react-jsx");
        }
        ProjectType::Solid => {
            compiler_options["jsx"] = serde_json::json!("preserve");
            compiler_options["jsxImportSource"] = serde_json::json!("solid-js");
        }
        _ => {
            if analysis.uses_jsx {
                compiler_options["jsx"] = serde_json::json!("react-jsx");
            }
        }
    }

    // Add baseUrl
    if let Some(base_url) = &options.base_url {
        compiler_options["baseUrl"] = serde_json::json!(base_url);
    } else {
        compiler_options["baseUrl"] = serde_json::json!(".");
    }

    // Add path mappings
    if !analysis.path_mappings.is_empty() {
        let mut paths = serde_json::Map::new();
        for (alias, targets) in &analysis.path_mappings {
            paths.insert(alias.clone(), serde_json::json!(targets));
        }
        compiler_options["paths"] = serde_json::Value::Object(paths);
    }

    let mut tsconfig = serde_json::json!({
        "compilerOptions": compiler_options
    });

    // Add include patterns
    let include: Vec<&str> = if options.include.is_empty() {
        vec!["src/**/*.ts", "src/**/*.tsx", "src/**/*.js", "src/**/*.jsx"]
    } else {
        options.include.iter().map(String::as_str).collect()
    };
    tsconfig["include"] = serde_json::json!(include);

    // Add exclude patterns
    let exclude: Vec<&str> = if options.exclude.is_empty() {
        vec!["node_modules", "dist", "build"]
    } else {
        options.exclude.iter().map(String::as_str).collect()
    };
    tsconfig["exclude"] = serde_json::json!(exclude);

    tsconfig
}

/// Serializes a JSON value to a pretty-printed string.
///
/// # Errors
///
/// * If JSON serialization fails
pub fn to_json_string(value: &serde_json::Value) -> Result<String, Error> {
    serde_json::to_string_pretty(value).map_err(Error::from)
}

/// Checks if a path contains a `node_modules` directory component.
///
/// This properly handles path separators on all platforms by using
/// `Path::components()` to check for exact segment matches.
fn is_in_node_modules(path: &str) -> bool {
    Path::new(path)
        .components()
        .any(|c| c.as_os_str() == "node_modules")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_extracted_file(path: &str, content: &str) -> ExtractedFile {
        ExtractedFile {
            path: std::path::PathBuf::from(path),
            content: content.to_string(),
            original_path: path.to_string(),
        }
    }

    #[test]
    fn test_analyze_dependencies_basic() {
        let files = vec![
            make_extracted_file(
                "src/index.ts",
                r"
                import React from 'react';
                import { useState } from 'react';
                import axios from 'axios';
                import { helper } from './utils';
            ",
            ),
            make_extracted_file(
                "src/utils.ts",
                r"
                export function helper() {}
            ",
            ),
        ];

        let analysis = analyze_dependencies(&files);

        assert!(analysis.external_packages.contains_key("react"));
        assert!(analysis.external_packages.contains_key("axios"));
        assert!(!analysis.external_packages.contains_key("./utils"));
        assert!(analysis.uses_typescript);
        assert!(analysis.frameworks.contains(&Framework::React));
    }

    #[test]
    fn test_analyze_scoped_packages() {
        let files = vec![make_extracted_file(
            "src/index.ts",
            r"
                import { something } from '@scope/package';
                import { other } from '@another/lib/subpath';
            ",
        )];

        let analysis = analyze_dependencies(&files);

        assert!(analysis.external_packages.contains_key("@scope/package"));
        assert!(analysis.external_packages.contains_key("@another/lib"));
    }

    #[test]
    fn test_project_type_detection() {
        let mut analysis = DependencyAnalysis {
            uses_typescript: true,
            ..Default::default()
        };

        // Plain TypeScript
        assert_eq!(ProjectType::detect(&analysis), ProjectType::TypeScript);

        // React with TypeScript
        analysis.frameworks.insert(Framework::React);
        assert_eq!(ProjectType::detect(&analysis), ProjectType::ReactTypeScript);

        // React without TypeScript
        analysis.uses_typescript = false;
        assert_eq!(ProjectType::detect(&analysis), ProjectType::React);

        // Angular takes precedence
        analysis.frameworks.insert(Framework::Angular);
        assert_eq!(ProjectType::detect(&analysis), ProjectType::Angular);
    }

    #[test]
    fn test_generate_package_json() {
        let mut analysis = DependencyAnalysis::default();
        analysis
            .external_packages
            .insert("react".to_string(), VersionInfo::default());
        analysis.external_packages.insert(
            "axios".to_string(),
            VersionInfo {
                version: Some("1.0.0".to_string()),
                source: VersionSource::Unknown,
            },
        );
        analysis.uses_typescript = true;
        analysis.frameworks.insert(Framework::React);

        let package_json = generate_package_json(&analysis, "my-app");

        assert_eq!(package_json["name"], "my-app");
        assert!(package_json["dependencies"]["react"].is_string());
        assert_eq!(package_json["dependencies"]["axios"], "1.0.0");
        assert!(package_json["devDependencies"]["typescript"].is_string());
    }

    #[test]
    fn test_generate_tsconfig() {
        let mut analysis = DependencyAnalysis {
            uses_typescript: true,
            ..Default::default()
        };
        analysis.frameworks.insert(Framework::React);
        analysis
            .path_mappings
            .insert("@/*".to_string(), vec!["src/*".to_string()]);

        let tsconfig = generate_tsconfig(&analysis, &TsConfigOptions::default());

        assert_eq!(tsconfig["compilerOptions"]["jsx"], "react-jsx");
        assert!(tsconfig["compilerOptions"]["paths"]["@/*"].is_array());
    }

    #[test]
    fn test_dynamic_imports_detected() {
        let files = vec![make_extracted_file(
            "src/index.ts",
            r"
                const LazyComponent = () => import('./LazyComponent');
                import('lodash').then(m => m.default);
            ",
        )];

        let analysis = analyze_dependencies(&files);

        // Dynamic import of external package should be detected
        assert!(analysis.external_packages.contains_key("lodash"));
    }

    #[test]
    fn test_is_in_node_modules() {
        // Should return true for paths inside node_modules
        assert!(is_in_node_modules("navigation/node_modules/axios/lib"));
        assert!(is_in_node_modules("node_modules/react/index.js"));
        assert!(is_in_node_modules("foo/node_modules/bar/node_modules/baz"));

        // Should return false for paths that just contain the string as a substring
        assert!(!is_in_node_modules("src/not_node_modules/foo"));
        assert!(!is_in_node_modules("my_node_modules_backup/foo"));
        assert!(!is_in_node_modules("node_modules_test/foo"));

        // Should return false for normal source paths
        assert!(!is_in_node_modules("src/components/Button.tsx"));
        assert!(!is_in_node_modules("shared-ui/src/index.ts"));
    }
}
