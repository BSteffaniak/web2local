#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! Build manifest generation for extracted web2local projects.
//!
//! This module generates a comprehensive manifest that describes:
//! - All extracted files and their metadata
//! - Project structure and dependencies
//! - Build configuration for common tools (Vite, Webpack, etc.)
//! - Source mapping information

use std::collections::BTreeMap;

use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Manifest errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Failed to serialize manifest.
    #[error("Serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    /// Invalid file path.
    #[error("Invalid path: {0}")]
    InvalidPath(String),

    /// IO error.
    #[error("IO error: {0}")]
    Io(String),
}

/// The main project manifest.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectManifest {
    /// Manifest format version.
    pub version: String,
    /// Project name.
    pub name: String,
    /// Original source URL.
    pub source_url: String,
    /// When the extraction was performed.
    pub extracted_at: String,
    /// Tool version used for extraction.
    pub tool_version: String,
    /// Project metadata.
    pub metadata: ProjectMetadata,
    /// All files in the project.
    pub files: Vec<FileEntry>,
    /// Detected dependencies.
    pub dependencies: BTreeMap<String, DependencyInfo>,
    /// Build configuration.
    pub build: BuildConfig,
    /// Source map information.
    pub source_maps: Vec<SourceMapInfo>,
    /// Extraction statistics.
    pub stats: ExtractionStats,
}

impl ProjectManifest {
    /// Creates a new project manifest.
    #[must_use]
    pub fn new(name: impl Into<String>, source_url: impl Into<String>) -> Self {
        Self {
            version: "1.0.0".to_string(),
            name: name.into(),
            source_url: source_url.into(),
            extracted_at: current_timestamp(),
            tool_version: env!("CARGO_PKG_VERSION").to_string(),
            metadata: ProjectMetadata::default(),
            files: Vec::new(),
            dependencies: BTreeMap::new(),
            build: BuildConfig::default(),
            source_maps: Vec::new(),
            stats: ExtractionStats::default(),
        }
    }

    /// Adds a file to the manifest.
    pub fn add_file(&mut self, entry: FileEntry) {
        self.stats.total_files += 1;
        self.stats.total_size += entry.size;

        match entry.file_type {
            FileType::JavaScript => self.stats.js_files += 1,
            FileType::TypeScript => self.stats.ts_files += 1,
            FileType::Css => self.stats.css_files += 1,
            FileType::Html => self.stats.html_files += 1,
            FileType::Json => self.stats.json_files += 1,
            FileType::Image | FileType::Font | FileType::Other => self.stats.other_files += 1,
        }

        self.files.push(entry);
    }

    /// Adds a dependency to the manifest.
    pub fn add_dependency(&mut self, name: impl Into<String>, info: DependencyInfo) {
        self.dependencies.insert(name.into(), info);
    }

    /// Adds source map information.
    pub fn add_source_map(&mut self, info: SourceMapInfo) {
        self.source_maps.push(info);
    }

    /// Serializes the manifest to JSON.
    ///
    /// # Errors
    ///
    /// Returns an error if serialization fails.
    pub fn to_json(&self) -> Result<String, Error> {
        serde_json::to_string_pretty(self).map_err(Error::from)
    }

    /// Serializes the manifest to compact JSON.
    ///
    /// # Errors
    ///
    /// Returns an error if serialization fails.
    pub fn to_json_compact(&self) -> Result<String, Error> {
        serde_json::to_string(self).map_err(Error::from)
    }

    /// Deserializes a manifest from JSON.
    ///
    /// # Errors
    ///
    /// Returns an error if deserialization fails.
    pub fn from_json(json: &str) -> Result<Self, Error> {
        serde_json::from_str(json).map_err(Error::from)
    }
}

/// Project metadata.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectMetadata {
    /// Detected framework (React, Vue, etc.).
    pub framework: Option<String>,
    /// Detected build tool (Vite, Webpack, etc.).
    pub build_tool: Option<String>,
    /// Whether TypeScript is used.
    pub uses_typescript: bool,
    /// Whether JSX is used.
    pub uses_jsx: bool,
    /// Detected CSS preprocessor.
    pub css_preprocessor: Option<String>,
    /// Entry points.
    pub entry_points: Vec<String>,
    /// Output directory.
    pub output_dir: String,
}

/// Information about a file in the project.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    /// Relative path within the project.
    pub path: String,
    /// Original path from source map.
    pub original_path: Option<String>,
    /// File type.
    pub file_type: FileType,
    /// File size in bytes.
    pub size: u64,
    /// SHA-256 hash of the content.
    pub hash: String,
    /// Whether this file was extracted from a source map.
    pub from_source_map: bool,
    /// Whether this is a stub file.
    pub is_stub: bool,
    /// Associated source map file.
    pub source_map: Option<String>,
    /// Bundle this file was extracted from.
    pub bundle_source: Option<String>,
}

impl FileEntry {
    /// Creates a new file entry.
    #[must_use]
    pub fn new(path: impl Into<String>, content: &[u8]) -> Self {
        let path = path.into();
        let file_type = FileType::from_path(&path);
        let hash = compute_hash(content);

        Self {
            path,
            original_path: None,
            file_type,
            size: content.len() as u64,
            hash,
            from_source_map: false,
            is_stub: false,
            source_map: None,
            bundle_source: None,
        }
    }

    /// Sets the original path.
    #[must_use]
    pub fn with_original_path(mut self, path: impl Into<String>) -> Self {
        self.original_path = Some(path.into());
        self
    }

    /// Marks this file as extracted from a source map.
    #[must_use]
    pub const fn from_source_map(mut self) -> Self {
        self.from_source_map = true;
        self
    }

    /// Marks this file as a stub.
    #[must_use]
    pub const fn as_stub(mut self) -> Self {
        self.is_stub = true;
        self
    }

    /// Sets the bundle source.
    #[must_use]
    pub fn with_bundle_source(mut self, bundle: impl Into<String>) -> Self {
        self.bundle_source = Some(bundle.into());
        self
    }
}

/// Type of file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FileType {
    /// JavaScript file.
    JavaScript,
    /// TypeScript file.
    TypeScript,
    /// CSS file.
    Css,
    /// HTML file.
    Html,
    /// JSON file.
    Json,
    /// Image file.
    Image,
    /// Font file.
    Font,
    /// Other file type.
    Other,
}

impl FileType {
    /// Detects file type from path.
    #[must_use]
    #[allow(clippy::case_sensitive_file_extension_comparisons)]
    pub fn from_path(path: &str) -> Self {
        let path_lower = path.to_lowercase();

        if path_lower.ends_with(".js")
            || path_lower.ends_with(".mjs")
            || path_lower.ends_with(".cjs")
            || path_lower.ends_with(".jsx")
        {
            Self::JavaScript
        } else if path_lower.ends_with(".ts")
            || path_lower.ends_with(".mts")
            || path_lower.ends_with(".cts")
            || path_lower.ends_with(".tsx")
        {
            Self::TypeScript
        } else if path_lower.ends_with(".css")
            || path_lower.ends_with(".scss")
            || path_lower.ends_with(".sass")
            || path_lower.ends_with(".less")
        {
            Self::Css
        } else if path_lower.ends_with(".html") || path_lower.ends_with(".htm") {
            Self::Html
        } else if path_lower.ends_with(".json") {
            Self::Json
        } else if path_lower.ends_with(".png")
            || path_lower.ends_with(".jpg")
            || path_lower.ends_with(".jpeg")
            || path_lower.ends_with(".gif")
            || path_lower.ends_with(".svg")
            || path_lower.ends_with(".webp")
            || path_lower.ends_with(".ico")
        {
            Self::Image
        } else if path_lower.ends_with(".woff")
            || path_lower.ends_with(".woff2")
            || path_lower.ends_with(".ttf")
            || path_lower.ends_with(".eot")
            || path_lower.ends_with(".otf")
        {
            Self::Font
        } else {
            Self::Other
        }
    }
}

/// Information about a dependency.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DependencyInfo {
    /// Detected version.
    pub version: Option<String>,
    /// How the version was detected.
    pub version_source: Option<String>,
    /// Whether this is a dev dependency.
    pub is_dev: bool,
    /// Whether this is a peer dependency.
    pub is_peer: bool,
    /// Import paths where this dependency is used.
    pub import_paths: Vec<String>,
}

impl DependencyInfo {
    /// Creates a new dependency info.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            version: None,
            version_source: None,
            is_dev: false,
            is_peer: false,
            import_paths: Vec::new(),
        }
    }

    /// Sets the version.
    #[must_use]
    pub fn with_version(mut self, version: impl Into<String>) -> Self {
        self.version = Some(version.into());
        self
    }

    /// Sets the version source.
    #[must_use]
    pub fn with_version_source(mut self, source: impl Into<String>) -> Self {
        self.version_source = Some(source.into());
        self
    }

    /// Marks as a dev dependency.
    #[must_use]
    pub const fn as_dev(mut self) -> Self {
        self.is_dev = true;
        self
    }

    /// Adds an import path.
    pub fn add_import_path(&mut self, path: impl Into<String>) {
        self.import_paths.push(path.into());
    }
}

impl Default for DependencyInfo {
    fn default() -> Self {
        Self::new()
    }
}

/// Build configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildConfig {
    /// Suggested build tool.
    pub tool: String,
    /// Build command.
    pub build_command: String,
    /// Dev command.
    pub dev_command: String,
    /// Suggested configuration files to generate.
    pub config_files: Vec<ConfigFile>,
}

impl Default for BuildConfig {
    fn default() -> Self {
        Self {
            tool: "vite".to_string(),
            build_command: "npm run build".to_string(),
            dev_command: "npm run dev".to_string(),
            config_files: Vec::new(),
        }
    }
}

/// A configuration file to generate.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigFile {
    /// File path.
    pub path: String,
    /// File content.
    pub content: String,
    /// Whether this file should overwrite existing.
    pub overwrite: bool,
}

impl ConfigFile {
    /// Creates a new config file.
    #[must_use]
    pub fn new(path: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            content: content.into(),
            overwrite: false,
        }
    }

    /// Marks this file to overwrite existing.
    #[must_use]
    pub const fn overwrite(mut self) -> Self {
        self.overwrite = true;
        self
    }
}

/// Information about a source map.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceMapInfo {
    /// The bundle file this source map is for.
    pub bundle: String,
    /// Source map file path.
    pub source_map_path: String,
    /// Number of sources in the source map.
    pub source_count: usize,
    /// Paths of sources extracted.
    pub sources: Vec<String>,
    /// Whether the source map was inline (data URI).
    pub was_inline: bool,
}

/// Extraction statistics.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExtractionStats {
    /// Total number of files.
    pub total_files: usize,
    /// Total size in bytes.
    pub total_size: u64,
    /// Number of JavaScript files.
    pub js_files: usize,
    /// Number of TypeScript files.
    pub ts_files: usize,
    /// Number of CSS files.
    pub css_files: usize,
    /// Number of HTML files.
    pub html_files: usize,
    /// Number of JSON files.
    pub json_files: usize,
    /// Number of other files.
    pub other_files: usize,
    /// Number of source maps processed.
    pub source_maps_processed: usize,
    /// Number of stub files generated.
    pub stub_files_generated: usize,
    /// Number of errors encountered.
    pub errors: usize,
}

/// Computes SHA-256 hash of content.
#[must_use]
pub fn compute_hash(content: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content);
    let result = hasher.finalize();
    hex_encode(&result)
}

/// Encodes bytes as hex string.
fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut acc, b| {
            let _ = write!(acc, "{b:02x}");
            acc
        })
}

/// Gets current timestamp as ISO 8601 string.
fn current_timestamp() -> String {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();

    // Simple ISO 8601 format (not using chrono to avoid dependencies)
    let secs = now.as_secs();
    let days = secs / 86400;
    let remaining = secs % 86400;
    let hours = remaining / 3600;
    let minutes = (remaining % 3600) / 60;
    let seconds = remaining % 60;

    // Approximate date calculation (good enough for timestamps)
    let years = 1970 + days / 365;
    let day_of_year = days % 365;
    let month = day_of_year / 30 + 1;
    let day = day_of_year % 30 + 1;

    format!("{years:04}-{month:02}-{day:02}T{hours:02}:{minutes:02}:{seconds:02}Z")
}

/// Generates a Vite configuration file.
#[must_use]
pub fn generate_vite_config(metadata: &ProjectMetadata) -> String {
    let mut config = String::from("import { defineConfig } from 'vite'\n");

    // Add framework plugin
    match metadata.framework.as_deref() {
        Some("react") => {
            config.push_str("import react from '@vitejs/plugin-react'\n\n");
            config.push_str("export default defineConfig({\n");
            config.push_str("  plugins: [react()],\n");
        }
        Some("vue") => {
            config.push_str("import vue from '@vitejs/plugin-vue'\n\n");
            config.push_str("export default defineConfig({\n");
            config.push_str("  plugins: [vue()],\n");
        }
        Some("solid") => {
            config.push_str("import solid from 'vite-plugin-solid'\n\n");
            config.push_str("export default defineConfig({\n");
            config.push_str("  plugins: [solid()],\n");
        }
        Some("svelte") => {
            config.push_str("import { svelte } from '@sveltejs/vite-plugin-svelte'\n\n");
            config.push_str("export default defineConfig({\n");
            config.push_str("  plugins: [svelte()],\n");
        }
        _ => {
            config.push_str("\nexport default defineConfig({\n");
            config.push_str("  plugins: [],\n");
        }
    }

    config.push_str("  build: {\n");
    config.push_str("    outDir: 'dist',\n");
    config.push_str("    sourcemap: true,\n");
    config.push_str("  },\n");
    config.push_str("})\n");

    config
}

/// Generates a tsconfig.json content.
#[must_use]
pub fn generate_tsconfig(metadata: &ProjectMetadata) -> String {
    let jsx = if metadata.uses_jsx {
        match metadata.framework.as_deref() {
            Some("solid") => "\"jsx\": \"preserve\",\n    \"jsxImportSource\": \"solid-js\",",
            _ => "\"jsx\": \"react-jsx\",",
        }
    } else {
        ""
    };

    format!(
        r#"{{
  "compilerOptions": {{
    "target": "ES2022",
    "module": "ESNext",
    "moduleResolution": "bundler",
    "strict": true,
    "esModuleInterop": true,
    "skipLibCheck": true,
    "forceConsistentCasingInFileNames": true,
    "resolveJsonModule": true,
    "isolatedModules": true,
    "noEmit": true,
    {jsx}
    "baseUrl": ".",
    "paths": {{
      "@/*": ["src/*"]
    }}
  }},
  "include": ["src/**/*.ts", "src/**/*.tsx", "src/**/*.js", "src/**/*.jsx"],
  "exclude": ["node_modules", "dist"]
}}"#
    )
}

/// Creates a manifest builder for fluent API.
#[must_use]
pub fn builder(name: impl Into<String>, source_url: impl Into<String>) -> ManifestBuilder {
    ManifestBuilder::new(name, source_url)
}

/// Builder for creating project manifests.
pub struct ManifestBuilder {
    manifest: ProjectManifest,
}

impl ManifestBuilder {
    /// Creates a new manifest builder.
    #[must_use]
    pub fn new(name: impl Into<String>, source_url: impl Into<String>) -> Self {
        Self {
            manifest: ProjectManifest::new(name, source_url),
        }
    }

    /// Sets the framework.
    #[must_use]
    pub fn framework(mut self, framework: impl Into<String>) -> Self {
        self.manifest.metadata.framework = Some(framework.into());
        self
    }

    /// Sets the build tool.
    #[must_use]
    pub fn build_tool(mut self, tool: impl Into<String>) -> Self {
        let tool_str = tool.into();
        self.manifest.metadata.build_tool = Some(tool_str.clone());
        self.manifest.build.tool = tool_str;
        self
    }

    /// Sets TypeScript usage.
    #[must_use]
    pub const fn uses_typescript(mut self, uses: bool) -> Self {
        self.manifest.metadata.uses_typescript = uses;
        self
    }

    /// Sets JSX usage.
    #[must_use]
    pub const fn uses_jsx(mut self, uses: bool) -> Self {
        self.manifest.metadata.uses_jsx = uses;
        self
    }

    /// Adds an entry point.
    #[must_use]
    pub fn entry_point(mut self, entry: impl Into<String>) -> Self {
        self.manifest.metadata.entry_points.push(entry.into());
        self
    }

    /// Adds a file.
    #[must_use]
    pub fn file(mut self, entry: FileEntry) -> Self {
        self.manifest.add_file(entry);
        self
    }

    /// Adds a dependency.
    #[must_use]
    pub fn dependency(mut self, name: impl Into<String>, info: DependencyInfo) -> Self {
        self.manifest.add_dependency(name, info);
        self
    }

    /// Adds a source map.
    #[must_use]
    pub fn source_map(mut self, info: SourceMapInfo) -> Self {
        self.manifest.add_source_map(info);
        self
    }

    /// Builds the manifest.
    #[must_use]
    pub fn build(self) -> ProjectManifest {
        self.manifest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_file_type_detection() {
        assert_eq!(FileType::from_path("app.js"), FileType::JavaScript);
        assert_eq!(FileType::from_path("app.jsx"), FileType::JavaScript);
        assert_eq!(FileType::from_path("app.ts"), FileType::TypeScript);
        assert_eq!(FileType::from_path("app.tsx"), FileType::TypeScript);
        assert_eq!(FileType::from_path("styles.css"), FileType::Css);
        assert_eq!(FileType::from_path("styles.scss"), FileType::Css);
        assert_eq!(FileType::from_path("index.html"), FileType::Html);
        assert_eq!(FileType::from_path("config.json"), FileType::Json);
        assert_eq!(FileType::from_path("logo.png"), FileType::Image);
        assert_eq!(FileType::from_path("font.woff2"), FileType::Font);
        assert_eq!(FileType::from_path("readme.md"), FileType::Other);
    }

    #[test]
    fn test_file_entry_creation() {
        let content = b"console.log('hello');";
        let entry = FileEntry::new("src/app.js", content);

        assert_eq!(entry.path, "src/app.js");
        assert_eq!(entry.file_type, FileType::JavaScript);
        assert_eq!(entry.size, content.len() as u64);
        assert!(!entry.hash.is_empty());
        assert!(!entry.from_source_map);
        assert!(!entry.is_stub);
    }

    #[test]
    fn test_file_entry_builder() {
        let entry = FileEntry::new("src/utils.ts", b"export const foo = 1;")
            .with_original_path("webpack://src/utils.ts")
            .from_source_map()
            .with_bundle_source("main.js");

        assert!(entry.from_source_map);
        assert_eq!(
            entry.original_path,
            Some("webpack://src/utils.ts".to_string())
        );
        assert_eq!(entry.bundle_source, Some("main.js".to_string()));
    }

    #[test]
    fn test_manifest_creation() {
        let manifest = ProjectManifest::new("my-app", "https://example.com");

        assert_eq!(manifest.name, "my-app");
        assert_eq!(manifest.source_url, "https://example.com");
        assert_eq!(manifest.version, "1.0.0");
        assert!(manifest.files.is_empty());
    }

    #[test]
    fn test_manifest_add_file() {
        let mut manifest = ProjectManifest::new("my-app", "https://example.com");

        manifest.add_file(FileEntry::new("src/app.js", b"// app"));
        manifest.add_file(FileEntry::new("src/app.ts", b"// ts"));
        manifest.add_file(FileEntry::new("src/styles.css", b"/* css */"));

        assert_eq!(manifest.stats.total_files, 3);
        assert_eq!(manifest.stats.js_files, 1);
        assert_eq!(manifest.stats.ts_files, 1);
        assert_eq!(manifest.stats.css_files, 1);
    }

    #[test]
    fn test_manifest_serialization() {
        let manifest = ProjectManifest::new("test-app", "https://test.com");

        let json = manifest.to_json().unwrap();
        assert!(json.contains("test-app"));
        assert!(json.contains("https://test.com"));

        let deserialized = ProjectManifest::from_json(&json).unwrap();
        assert_eq!(deserialized.name, manifest.name);
    }

    #[test]
    fn test_manifest_builder() {
        let manifest = builder("my-app", "https://example.com")
            .framework("react")
            .uses_typescript(true)
            .uses_jsx(true)
            .entry_point("src/main.tsx")
            .file(FileEntry::new("src/main.tsx", b"// main"))
            .dependency("react", DependencyInfo::new().with_version("18.2.0"))
            .build();

        assert_eq!(manifest.metadata.framework, Some("react".to_string()));
        assert!(manifest.metadata.uses_typescript);
        assert!(manifest.metadata.uses_jsx);
        assert_eq!(manifest.files.len(), 1);
        assert!(manifest.dependencies.contains_key("react"));
    }

    #[test]
    fn test_dependency_info_builder() {
        let dep = DependencyInfo::new()
            .with_version("1.0.0")
            .with_version_source("source_map")
            .as_dev();

        assert_eq!(dep.version, Some("1.0.0".to_string()));
        assert_eq!(dep.version_source, Some("source_map".to_string()));
        assert!(dep.is_dev);
    }

    #[test]
    fn test_compute_hash() {
        let hash = compute_hash(b"hello world");
        assert_eq!(hash.len(), 64); // SHA-256 produces 32 bytes = 64 hex chars

        // Same content should produce same hash
        let hash2 = compute_hash(b"hello world");
        assert_eq!(hash, hash2);

        // Different content should produce different hash
        let hash3 = compute_hash(b"hello world!");
        assert_ne!(hash, hash3);
    }

    #[test]
    fn test_generate_vite_config() {
        let metadata = ProjectMetadata {
            framework: Some("react".to_string()),
            uses_jsx: true,
            ..Default::default()
        };

        let config = generate_vite_config(&metadata);
        assert!(config.contains("@vitejs/plugin-react"));
        assert!(config.contains("react()"));
    }

    #[test]
    fn test_generate_tsconfig() {
        let metadata = ProjectMetadata {
            uses_jsx: true,
            framework: Some("react".to_string()),
            ..Default::default()
        };

        let config = generate_tsconfig(&metadata);
        assert!(config.contains("react-jsx"));
        assert!(config.contains("ESNext"));
    }

    #[test]
    fn test_config_file() {
        let config = ConfigFile::new("vite.config.ts", "export default {}").overwrite();

        assert_eq!(config.path, "vite.config.ts");
        assert!(config.overwrite);
    }
}
