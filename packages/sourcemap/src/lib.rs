#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! Source map parsing and extraction for web2local.
//!
//! Parses JavaScript/CSS source maps and extracts the original source files
//! with proper path normalization for various bundlers (webpack, Vite, Rollup).

use std::path::{Path, PathBuf};

use base64::Engine;
use serde::{Deserialize, Serialize};

/// Source map parsing errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// JSON parsing error.
    #[error("Failed to parse source map JSON: {0}")]
    Json(#[from] serde_json::Error),

    /// Invalid data URI format.
    #[error("Invalid data URI format")]
    InvalidDataUri,

    /// Base64 decoding error.
    #[error("Failed to decode base64: {0}")]
    Base64(#[from] base64::DecodeError),

    /// UTF-8 decoding error.
    #[error("Invalid UTF-8 in source map: {0}")]
    Utf8(#[from] std::string::FromUtf8Error),

    /// Source map version mismatch.
    #[error("Unsupported source map version: {0}")]
    UnsupportedVersion(u32),
}

/// A parsed source map.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceMap {
    /// Source map version (should be 3).
    pub version: u32,

    /// The generated file this map is for.
    #[serde(default)]
    pub file: Option<String>,

    /// Root path to prepend to source paths.
    #[serde(default)]
    pub source_root: Option<String>,

    /// List of original source file paths.
    pub sources: Vec<String>,

    /// Original source file contents (may contain nulls).
    #[serde(default)]
    pub sources_content: Vec<Option<String>>,

    /// List of symbol names used in mappings.
    #[serde(default)]
    pub names: Vec<String>,

    /// The VLQ-encoded mappings.
    pub mappings: String,
}

impl SourceMap {
    /// Parses a source map from a JSON string.
    ///
    /// # Errors
    ///
    /// * If JSON parsing fails
    /// * If the source map version is not 3
    pub fn parse(json: &str) -> Result<Self, Error> {
        let map: Self = serde_json::from_str(json)?;

        if map.version != 3 {
            return Err(Error::UnsupportedVersion(map.version));
        }

        Ok(map)
    }

    /// Parses a source map from a data URI.
    ///
    /// Supports both base64-encoded and URL-encoded data URIs.
    ///
    /// # Errors
    ///
    /// * If the data URI format is invalid
    /// * If base64 decoding fails
    /// * If JSON parsing fails
    pub fn from_data_uri(data_uri: &str) -> Result<Self, Error> {
        // data:application/json;base64,... or data:application/json;charset=utf-8,...
        let data_uri = data_uri.trim();

        if !data_uri.starts_with("data:") {
            return Err(Error::InvalidDataUri);
        }

        // Find the comma that separates metadata from content
        let comma_pos = data_uri.find(',').ok_or(Error::InvalidDataUri)?;
        let metadata = &data_uri[5..comma_pos]; // Skip "data:"
        let content = &data_uri[comma_pos + 1..];

        let json = if metadata.contains("base64") {
            let decoded = base64::engine::general_purpose::STANDARD.decode(content)?;
            String::from_utf8(decoded)?
        } else {
            // URL-encoded
            urlencoded_decode(content)
        };

        Self::parse(&json)
    }

    /// Extracts all source files from the source map.
    #[must_use]
    pub fn extract_files(&self) -> Vec<ExtractedFile> {
        self.sources
            .iter()
            .enumerate()
            .filter_map(|(i, source_path)| {
                let content = self
                    .sources_content
                    .get(i)
                    .and_then(std::clone::Clone::clone)?;

                let normalized_path = normalize_path(source_path, self.source_root.as_deref());

                Some(ExtractedFile {
                    path: normalized_path,
                    content,
                    original_path: source_path.clone(),
                })
            })
            .collect()
    }

    /// Returns the number of sources in the map.
    #[must_use]
    pub const fn source_count(&self) -> usize {
        self.sources.len()
    }

    /// Returns the number of sources with content.
    #[must_use]
    pub fn sources_with_content_count(&self) -> usize {
        self.sources_content.iter().filter(|c| c.is_some()).count()
    }
}

/// An extracted source file.
#[derive(Debug, Clone)]
pub struct ExtractedFile {
    /// The normalized file path.
    pub path: PathBuf,

    /// The file content.
    pub content: String,

    /// The original path from the source map.
    pub original_path: String,
}

/// Normalizes a source path from a source map.
///
/// Handles various bundler-specific path formats:
/// - `webpack://` prefixes
/// - `\u0000` virtual module prefixes (Vite)
/// - Relative paths with `..` segments
/// - Source root application
#[must_use]
pub fn normalize_path(source_path: &str, source_root: Option<&str>) -> PathBuf {
    let mut path = source_path.to_string();

    // Strip webpack:// prefix and package name
    if let Some(stripped) = path.strip_prefix("webpack://") {
        path = stripped.to_string();
        // Remove the package name segment if present (e.g., "webpack://my-app/./src/file.ts")
        if let Some(slash_pos) = path.find('/')
            && !path[..slash_pos].starts_with('.')
        {
            path = path[slash_pos..].to_string();
        }
    }

    // Strip Vite virtual module prefix (\u0000 or actual null byte)
    path = path
        .trim_start_matches('\0')
        .trim_start_matches("\\u0000")
        .to_string();

    // Strip leading ./ for consistency
    if let Some(stripped) = path.strip_prefix("./") {
        path = stripped.to_string();
    }

    // Apply source root if present
    if let Some(root) = source_root
        && !path.starts_with('/')
        && !path.contains("://")
    {
        let root = root.trim_end_matches('/');
        path = format!("{root}/{path}");
    }

    // Strip leading / for relative output
    if let Some(stripped) = path.strip_prefix('/') {
        path = stripped.to_string();
    }

    // Resolve .. segments
    normalize_path_segments(&path)
}

/// Resolves `..` and `.` segments in a path.
fn normalize_path_segments(path: &str) -> PathBuf {
    let mut components: Vec<&str> = Vec::new();

    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                components.pop();
            }
            s => components.push(s),
        }
    }

    PathBuf::from(components.join("/"))
}

/// Finds a `sourceMappingURL` comment in source content.
///
/// Supports both single-line (`//# sourceMappingURL=...`) and
/// multi-line (`/*# sourceMappingURL=... */`) formats.
#[must_use]
pub fn find_source_map_url(content: &str) -> Option<String> {
    // Check last few lines for the comment
    for line in content.lines().rev().take(5) {
        let line = line.trim();

        // Single-line format: //# sourceMappingURL=...
        if let Some(url) = line
            .strip_prefix("//# sourceMappingURL=")
            .or_else(|| line.strip_prefix("//@ sourceMappingURL="))
        {
            return Some(url.trim().to_string());
        }

        // Multi-line format: /*# sourceMappingURL=... */
        if (line.starts_with("/*#") || line.starts_with("/*@"))
            && let Some(start) = line.find("sourceMappingURL=")
        {
            let rest = &line[start + 17..];
            let end = rest.find([' ', '*']).unwrap_or(rest.len());
            return Some(rest[..end].trim().to_string());
        }
    }

    None
}

/// Checks if a URL is a data URI.
#[must_use]
pub fn is_data_uri(url: &str) -> bool {
    url.trim().starts_with("data:")
}

/// Extracts the file extension from a path.
#[must_use]
pub fn get_extension(path: &Path) -> Option<&str> {
    path.extension().and_then(|e| e.to_str())
}

/// Simple URL decoding for data URIs.
fn urlencoded_decode(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let mut chars = s.chars();

    while let Some(c) = chars.next() {
        if c == '%' {
            let hex: String = chars.by_ref().take(2).collect();
            if hex.len() == 2
                && let Ok(byte) = u8::from_str_radix(&hex, 16)
            {
                result.push(byte as char);
                continue;
            }
            result.push('%');
            result.push_str(&hex);
        } else if c == '+' {
            result.push(' ');
        } else {
            result.push(c);
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_source_map() {
        let json = r#"{
            "version": 3,
            "sources": ["src/index.ts", "src/utils.ts"],
            "sourcesContent": ["const x = 1;", "export function foo() {}"],
            "names": [],
            "mappings": "AAAA"
        }"#;

        let map = SourceMap::parse(json).unwrap();
        assert_eq!(map.version, 3);
        assert_eq!(map.sources.len(), 2);
        assert_eq!(map.sources_with_content_count(), 2);
    }

    #[test]
    fn test_parse_source_map_with_nulls() {
        let json = r#"{
            "version": 3,
            "sources": ["src/a.ts", "src/b.ts", "src/c.ts"],
            "sourcesContent": ["content a", null, "content c"],
            "names": [],
            "mappings": ""
        }"#;

        let map = SourceMap::parse(json).unwrap();
        assert_eq!(map.sources_with_content_count(), 2);

        let files = map.extract_files();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].content, "content a");
        assert_eq!(files[1].content, "content c");
    }

    #[test]
    fn test_normalize_path_webpack() {
        assert_eq!(
            normalize_path("webpack://my-app/./src/index.ts", None),
            PathBuf::from("src/index.ts")
        );

        assert_eq!(
            normalize_path("webpack://my-app/src/utils.ts", None),
            PathBuf::from("src/utils.ts")
        );
    }

    #[test]
    fn test_normalize_path_vite() {
        assert_eq!(
            normalize_path("\0/src/App.tsx", None),
            PathBuf::from("src/App.tsx")
        );

        assert_eq!(
            normalize_path("\\u0000/virtual:module", None),
            PathBuf::from("virtual:module")
        );
    }

    #[test]
    fn test_normalize_path_with_source_root() {
        assert_eq!(
            normalize_path("index.ts", Some("src/")),
            PathBuf::from("src/index.ts")
        );

        assert_eq!(
            normalize_path("utils/helper.ts", Some("/app/src")),
            PathBuf::from("app/src/utils/helper.ts")
        );
    }

    #[test]
    fn test_normalize_path_with_parent_refs() {
        assert_eq!(
            normalize_path("src/../lib/utils.ts", None),
            PathBuf::from("lib/utils.ts")
        );

        assert_eq!(
            normalize_path("./src/./utils/../helper.ts", None),
            PathBuf::from("src/helper.ts")
        );
    }

    #[test]
    fn test_find_source_map_url() {
        let content = r#"
            console.log("hello");
            //# sourceMappingURL=bundle.js.map
        "#;
        assert_eq!(
            find_source_map_url(content),
            Some("bundle.js.map".to_string())
        );

        let content_old = r#"
            console.log("hello");
            //@ sourceMappingURL=old.js.map
        "#;
        assert_eq!(
            find_source_map_url(content_old),
            Some("old.js.map".to_string())
        );

        let content_css = r"
            .foo { color: red; }
            /*# sourceMappingURL=styles.css.map */
        ";
        assert_eq!(
            find_source_map_url(content_css),
            Some("styles.css.map".to_string())
        );

        let content_data = "//# sourceMappingURL=data:application/json;base64,eyJ2ZXJzaW9uIjozfQ==";
        let url = find_source_map_url(content_data).unwrap();
        assert!(url.starts_with("data:"));
    }

    #[test]
    fn test_is_data_uri() {
        assert!(is_data_uri(
            "data:application/json;base64,eyJ2ZXJzaW9uIjozfQ=="
        ));
        assert!(is_data_uri("  data:text/plain,hello  "));
        assert!(!is_data_uri("bundle.js.map"));
        assert!(!is_data_uri("https://example.com/map.js.map"));
    }

    #[test]
    fn test_from_data_uri() {
        let data_uri = "data:application/json;base64,eyJ2ZXJzaW9uIjozLCJzb3VyY2VzIjpbXSwibmFtZXMiOltdLCJtYXBwaW5ncyI6IiJ9";
        let map = SourceMap::from_data_uri(data_uri).unwrap();
        assert_eq!(map.version, 3);
    }

    #[test]
    fn test_extract_files() {
        let json = r#"{
            "version": 3,
            "sourceRoot": "src/",
            "sources": ["index.ts", "utils/helper.ts"],
            "sourcesContent": ["// index", "// helper"],
            "names": [],
            "mappings": ""
        }"#;

        let map = SourceMap::parse(json).unwrap();
        let files = map.extract_files();

        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, PathBuf::from("src/index.ts"));
        assert_eq!(files[0].content, "// index");
        assert_eq!(files[1].path, PathBuf::from("src/utils/helper.ts"));
    }
}
