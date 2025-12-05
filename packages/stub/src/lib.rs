#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! Stub file generation for missing modules in web2local.
//!
//! When extracting source maps, some modules may be missing or incomplete.
//! This module generates stub files that provide:
//! - Type-safe placeholders for TypeScript
//! - Runtime stubs that won't crash
//! - CSS module stubs with class name exports

use std::collections::BTreeSet;

/// Stub generation errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Failed to generate stub content.
    #[error("Stub generation failed: {0}")]
    Generation(String),
}

/// Type of stub to generate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StubType {
    /// JavaScript module stub.
    JavaScript,
    /// TypeScript module stub with type declarations.
    TypeScript,
    /// TypeScript declaration file (.d.ts).
    Declaration,
    /// CSS module stub.
    CssModule,
    /// JSON stub.
    Json,
    /// Asset stub (images, fonts, etc.).
    Asset,
}

impl StubType {
    /// Detects the stub type from a file path.
    #[must_use]
    #[allow(clippy::case_sensitive_file_extension_comparisons)] // path is already lowercased
    pub fn from_path(path: &str) -> Self {
        let path_lower = path.to_lowercase();

        if path_lower.ends_with(".d.ts") {
            Self::Declaration
        } else if path_lower.ends_with(".ts") || path_lower.ends_with(".tsx") {
            Self::TypeScript
        } else if path_lower.ends_with(".module.css")
            || path_lower.ends_with(".module.scss")
            || path_lower.ends_with(".module.sass")
            || path_lower.ends_with(".module.less")
        {
            Self::CssModule
        } else if path_lower.ends_with(".json") {
            Self::Json
        } else if path_lower.ends_with(".png")
            || path_lower.ends_with(".jpg")
            || path_lower.ends_with(".jpeg")
            || path_lower.ends_with(".gif")
            || path_lower.ends_with(".svg")
            || path_lower.ends_with(".webp")
            || path_lower.ends_with(".ico")
            || path_lower.ends_with(".woff")
            || path_lower.ends_with(".woff2")
            || path_lower.ends_with(".ttf")
            || path_lower.ends_with(".eot")
            || path_lower.ends_with(".otf")
        {
            Self::Asset
        } else {
            Self::JavaScript
        }
    }

    /// Returns the file extension for this stub type.
    #[must_use]
    pub const fn extension(&self) -> &'static str {
        match self {
            Self::JavaScript => "js",
            Self::TypeScript => "ts",
            Self::Declaration => "d.ts",
            Self::CssModule => "module.css",
            Self::Json => "json",
            Self::Asset => "",
        }
    }
}

/// Configuration for stub generation.
#[derive(Debug, Clone, Default)]
pub struct StubConfig {
    /// Whether to include comments explaining the stub.
    pub include_comments: bool,
    /// Whether to export a default value.
    pub export_default: bool,
    /// Named exports to include.
    pub named_exports: BTreeSet<String>,
    /// CSS class names for CSS module stubs.
    pub css_classes: BTreeSet<String>,
    /// Whether to use TypeScript any type vs unknown.
    pub use_any_type: bool,
}

impl StubConfig {
    /// Creates a new config with comments enabled.
    #[must_use]
    pub fn with_comments() -> Self {
        Self {
            include_comments: true,
            ..Default::default()
        }
    }

    /// Creates a config for a module with a default export.
    #[must_use]
    pub fn with_default_export() -> Self {
        Self {
            export_default: true,
            ..Default::default()
        }
    }

    /// Adds named exports.
    #[must_use]
    pub fn with_named_exports(mut self, exports: impl IntoIterator<Item = String>) -> Self {
        self.named_exports.extend(exports);
        self
    }

    /// Adds CSS class names.
    #[must_use]
    pub fn with_css_classes(mut self, classes: impl IntoIterator<Item = String>) -> Self {
        self.css_classes.extend(classes);
        self
    }
}

/// Generates a stub for a missing module.
#[must_use]
pub fn generate_stub(stub_type: StubType, config: &StubConfig) -> String {
    match stub_type {
        StubType::JavaScript => generate_js_stub(config),
        StubType::TypeScript => generate_ts_stub(config),
        StubType::Declaration => generate_dts_stub(config),
        StubType::CssModule => generate_css_module_stub(config),
        StubType::Json => generate_json_stub(config),
        StubType::Asset => generate_asset_stub(config),
    }
}

/// Generates a JavaScript stub.
fn generate_js_stub(config: &StubConfig) -> String {
    let mut lines = Vec::new();

    if config.include_comments {
        lines.push("// Auto-generated stub for missing module".to_string());
        lines.push(
            "// This file was created because the original source was not available".to_string(),
        );
        lines.push(String::new());
    }

    // Named exports
    for name in &config.named_exports {
        lines.push(format!("export const {name} = undefined;"));
    }

    if !config.named_exports.is_empty() && config.export_default {
        lines.push(String::new());
    }

    // Default export
    if config.export_default {
        lines.push("export default undefined;".to_string());
    }

    // If no exports, add a minimal export
    if config.named_exports.is_empty() && !config.export_default {
        lines.push("export {};".to_string());
    }

    lines.join("\n")
}

/// Generates a TypeScript stub.
fn generate_ts_stub(config: &StubConfig) -> String {
    let mut lines = Vec::new();
    let type_annotation = if config.use_any_type {
        "any"
    } else {
        "unknown"
    };

    if config.include_comments {
        lines.push("// Auto-generated stub for missing module".to_string());
        lines.push(
            "// This file was created because the original source was not available".to_string(),
        );
        lines.push(String::new());
    }

    // Named exports
    for name in &config.named_exports {
        lines.push(format!(
            "export const {name}: {type_annotation} = undefined;"
        ));
    }

    if !config.named_exports.is_empty() && config.export_default {
        lines.push(String::new());
    }

    // Default export
    if config.export_default {
        lines.push(format!("const _default: {type_annotation} = undefined;"));
        lines.push("export default _default;".to_string());
    }

    // If no exports, add a minimal export
    if config.named_exports.is_empty() && !config.export_default {
        lines.push("export {};".to_string());
    }

    lines.join("\n")
}

/// Generates a TypeScript declaration stub.
fn generate_dts_stub(config: &StubConfig) -> String {
    let mut lines = Vec::new();
    let type_annotation = if config.use_any_type {
        "any"
    } else {
        "unknown"
    };

    if config.include_comments {
        lines.push("// Auto-generated type declaration stub".to_string());
        lines.push(String::new());
    }

    // Named exports
    for name in &config.named_exports {
        lines.push(format!("export declare const {name}: {type_annotation};"));
    }

    if !config.named_exports.is_empty() && config.export_default {
        lines.push(String::new());
    }

    // Default export
    if config.export_default {
        lines.push(format!("declare const _default: {type_annotation};"));
        lines.push("export default _default;".to_string());
    }

    // If no exports, create an empty module declaration
    if config.named_exports.is_empty() && !config.export_default {
        lines.push("export {};".to_string());
    }

    lines.join("\n")
}

/// Generates a CSS module stub.
fn generate_css_module_stub(config: &StubConfig) -> String {
    let mut lines = Vec::new();

    if config.include_comments {
        lines.push("/* Auto-generated CSS module stub */".to_string());
        lines.push(String::new());
    }

    // Generate placeholder CSS for each class
    for class in &config.css_classes {
        lines.push(format!(".{class} {{}}"));
    }

    // If no classes, add a root class
    if config.css_classes.is_empty() {
        lines.push(".stub {}".to_string());
    }

    lines.join("\n")
}

/// Generates a JSON stub.
fn generate_json_stub(config: &StubConfig) -> String {
    if config.include_comments {
        // JSON doesn't support comments, so we add a _comment field
        "{\n  \"_stub\": true,\n  \"_comment\": \"Auto-generated stub for missing JSON file\"\n}"
            .to_string()
    } else {
        "{}".to_string()
    }
}

/// Generates an asset stub (returns a comment explaining the missing asset).
fn generate_asset_stub(config: &StubConfig) -> String {
    if config.include_comments {
        "/* Missing asset - this file should be replaced with the actual asset */".to_string()
    } else {
        String::new()
    }
}

/// Generates a TypeScript declaration for a CSS module.
#[must_use]
pub fn generate_css_module_declaration(classes: &BTreeSet<String>) -> String {
    let mut lines = vec![
        "// Auto-generated CSS module type declarations".to_string(),
        String::new(),
        "declare const styles: {".to_string(),
    ];

    for class in classes {
        // Convert kebab-case to valid JS identifier if needed
        let safe_name = if class.contains('-') {
            format!("  readonly \"{class}\": string;")
        } else {
            format!("  readonly {class}: string;")
        };
        lines.push(safe_name);
    }

    lines.push("};".to_string());
    lines.push(String::new());
    lines.push("export default styles;".to_string());

    lines.join("\n")
}

/// Generates a barrel file (index.ts) that re-exports from multiple modules.
#[must_use]
pub fn generate_barrel_file(modules: &[&str], use_typescript: bool) -> String {
    let mut lines = Vec::new();

    let _ = use_typescript; // May be used for TypeScript-specific comments in the future
    lines.push("// Auto-generated barrel file".to_string());
    lines.push(String::new());

    for module in modules {
        // Strip extension for the import
        let import_path = module
            .strip_suffix(".ts")
            .or_else(|| module.strip_suffix(".tsx"))
            .or_else(|| module.strip_suffix(".js"))
            .or_else(|| module.strip_suffix(".jsx"))
            .unwrap_or(module);

        lines.push(format!("export * from './{import_path}';"));
    }

    lines.join("\n")
}

/// Generates a package.json stub for a missing package.
#[must_use]
pub fn generate_package_stub(name: &str, version: &str) -> String {
    format!(
        r#"{{
  "name": "{name}",
  "version": "{version}",
  "main": "index.js",
  "types": "index.d.ts",
  "_stub": true,
  "_comment": "Auto-generated stub package"
}}"#
    )
}

/// Information about a generated stub.
#[derive(Debug, Clone)]
pub struct GeneratedStub {
    /// The file path for the stub.
    pub path: String,
    /// The stub content.
    pub content: String,
    /// The type of stub.
    pub stub_type: StubType,
}

/// Generates stubs for a list of missing modules.
#[must_use]
pub fn generate_stubs_for_missing(
    missing_modules: &[&str],
    config: &StubConfig,
) -> Vec<GeneratedStub> {
    missing_modules
        .iter()
        .map(|path| {
            let stub_type = StubType::from_path(path);
            let content = generate_stub(stub_type, config);
            GeneratedStub {
                path: (*path).to_string(),
                content,
                stub_type,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stub_type_from_path() {
        assert_eq!(StubType::from_path("foo.js"), StubType::JavaScript);
        assert_eq!(StubType::from_path("foo.ts"), StubType::TypeScript);
        assert_eq!(StubType::from_path("foo.tsx"), StubType::TypeScript);
        assert_eq!(StubType::from_path("foo.d.ts"), StubType::Declaration);
        assert_eq!(StubType::from_path("foo.module.css"), StubType::CssModule);
        assert_eq!(StubType::from_path("foo.module.scss"), StubType::CssModule);
        assert_eq!(StubType::from_path("foo.json"), StubType::Json);
        assert_eq!(StubType::from_path("foo.png"), StubType::Asset);
        assert_eq!(StubType::from_path("foo.woff2"), StubType::Asset);
    }

    #[test]
    fn test_generate_js_stub() {
        let config = StubConfig {
            include_comments: false,
            export_default: true,
            named_exports: ["foo", "bar"].iter().map(|s| (*s).to_string()).collect(),
            ..Default::default()
        };

        let stub = generate_stub(StubType::JavaScript, &config);
        assert!(stub.contains("export const foo"));
        assert!(stub.contains("export const bar"));
        assert!(stub.contains("export default"));
    }

    #[test]
    fn test_generate_ts_stub() {
        let config = StubConfig {
            include_comments: true,
            export_default: true,
            use_any_type: false,
            ..Default::default()
        };

        let stub = generate_stub(StubType::TypeScript, &config);
        assert!(stub.contains("Auto-generated"));
        assert!(stub.contains(": unknown"));
        assert!(stub.contains("export default"));
    }

    #[test]
    fn test_generate_css_module_stub() {
        let config = StubConfig {
            css_classes: ["container", "header", "btn-primary"]
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            ..Default::default()
        };

        let stub = generate_stub(StubType::CssModule, &config);
        assert!(stub.contains(".container"));
        assert!(stub.contains(".header"));
        assert!(stub.contains(".btn-primary"));
    }

    #[test]
    fn test_generate_css_module_declaration() {
        let classes: BTreeSet<String> = ["container", "btn-primary"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();

        let decl = generate_css_module_declaration(&classes);
        assert!(decl.contains("readonly container: string"));
        assert!(decl.contains("readonly \"btn-primary\": string"));
        assert!(decl.contains("export default styles"));
    }

    #[test]
    fn test_generate_json_stub() {
        let config = StubConfig::with_comments();
        let stub = generate_stub(StubType::Json, &config);
        assert!(stub.contains("\"_stub\": true"));
    }

    #[test]
    fn test_generate_barrel_file() {
        let modules = vec!["Button.tsx", "Input.tsx", "Modal.ts"];
        let barrel = generate_barrel_file(&modules, true);

        assert!(barrel.contains("export * from './Button'"));
        assert!(barrel.contains("export * from './Input'"));
        assert!(barrel.contains("export * from './Modal'"));
    }

    #[test]
    fn test_generate_package_stub() {
        let pkg = generate_package_stub("@missing/package", "0.0.0");
        assert!(pkg.contains("\"name\": \"@missing/package\""));
        assert!(pkg.contains("\"version\": \"0.0.0\""));
        assert!(pkg.contains("\"_stub\": true"));
    }

    #[test]
    fn test_generate_stubs_for_missing() {
        let missing = vec!["utils.ts", "styles.module.css", "config.json"];
        let config = StubConfig::default();

        let stubs = generate_stubs_for_missing(&missing, &config);
        assert_eq!(stubs.len(), 3);
        assert_eq!(stubs[0].stub_type, StubType::TypeScript);
        assert_eq!(stubs[1].stub_type, StubType::CssModule);
        assert_eq!(stubs[2].stub_type, StubType::Json);
    }

    #[test]
    fn test_config_builder() {
        let config = StubConfig::with_comments()
            .with_named_exports(vec!["foo".to_string(), "bar".to_string()])
            .with_css_classes(vec!["container".to_string()]);

        assert!(config.include_comments);
        assert!(config.named_exports.contains("foo"));
        assert!(config.css_classes.contains("container"));
    }
}
