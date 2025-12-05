#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! CSS processing and extraction for web2local.
//!
//! Provides utilities for:
//! - Extracting and resolving CSS imports (`@import`)
//! - Processing CSS `url()` references
//! - Detecting CSS modules and their class names
//! - Basic CSS minification reversal (beautification)

use std::collections::{BTreeMap, BTreeSet};

use regex::Regex;

/// CSS processing errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Invalid CSS syntax.
    #[error("CSS syntax error: {0}")]
    Syntax(String),

    /// Failed to resolve import.
    #[error("Failed to resolve import: {0}")]
    ImportResolution(String),

    /// Regex compilation error.
    #[error("Regex error: {0}")]
    Regex(#[from] regex::Error),
}

/// A CSS import statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CssImport {
    /// The import URL or path.
    pub url: String,
    /// Media query if present (e.g., "screen", "print").
    pub media: Option<String>,
    /// Whether this is a CSS module import.
    pub is_module: bool,
    /// Layer name if using `@layer`.
    pub layer: Option<String>,
}

/// A CSS `url()` reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CssUrl {
    /// The URL path.
    pub url: String,
    /// The property where this URL was found (e.g., "background-image").
    pub property: String,
    /// Whether this is a data URI.
    pub is_data_uri: bool,
}

/// Result of analyzing a CSS file.
#[derive(Debug, Clone, Default)]
pub struct CssAnalysis {
    /// Import statements found.
    pub imports: Vec<CssImport>,
    /// URL references found.
    pub urls: Vec<CssUrl>,
    /// CSS custom properties (variables) defined.
    pub custom_properties: BTreeMap<String, String>,
    /// Class names found (for CSS modules).
    pub class_names: BTreeSet<String>,
    /// Whether this appears to be a CSS module.
    pub is_css_module: bool,
    /// Font faces defined.
    pub font_faces: Vec<FontFace>,
    /// Keyframe animation names.
    pub keyframes: BTreeSet<String>,
}

/// A `@font-face` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFace {
    /// Font family name.
    pub family: String,
    /// Font sources (URLs).
    pub sources: Vec<String>,
    /// Font weight.
    pub weight: Option<String>,
    /// Font style.
    pub style: Option<String>,
}

/// CSS analyzer for extracting information from stylesheets.
#[derive(Debug)]
#[allow(clippy::struct_field_names)]
pub struct CssAnalyzer {
    import_regex: Regex,
    url_regex: Regex,
    class_regex: Regex,
    custom_prop_regex: Regex,
    font_face_regex: Regex,
    keyframes_regex: Regex,
}

impl Default for CssAnalyzer {
    fn default() -> Self {
        Self::new().expect("Default regexes should compile")
    }
}

impl CssAnalyzer {
    /// Creates a new CSS analyzer.
    ///
    /// # Errors
    ///
    /// Returns an error if regex compilation fails.
    pub fn new() -> Result<Self, Error> {
        Ok(Self {
            // @import url("...") or @import "..."
            import_regex: Regex::new(
                r#"@import\s+(?:url\s*\(\s*)?["']([^"']+)["']\s*\)?([^;]*);"#,
            )?,
            // url("...") or url('...') or url(...)
            url_regex: Regex::new(r#"url\s*\(\s*["']?([^"')]+)["']?\s*\)"#)?,
            // .className or #idName
            class_regex: Regex::new(r"\.([a-zA-Z_][\w-]*)")?,
            // --custom-property: value
            custom_prop_regex: Regex::new(r"(--[\w-]+)\s*:\s*([^;]+)")?,
            // @font-face { ... }
            font_face_regex: Regex::new(r"@font-face\s*\{([^}]+)\}")?,
            // @keyframes name { ... }
            keyframes_regex: Regex::new(r"@keyframes\s+([\w-]+)")?,
        })
    }

    /// Analyzes a CSS file and extracts information.
    #[must_use]
    pub fn analyze(&self, content: &str) -> CssAnalysis {
        let mut analysis = CssAnalysis::default();

        // Extract imports
        for caps in self.import_regex.captures_iter(content) {
            if let Some(url) = caps.get(1) {
                let media = caps.get(2).map(|m| m.as_str().trim().to_string());
                let media = if media.as_ref().is_some_and(std::string::String::is_empty) {
                    None
                } else {
                    media
                };

                analysis.imports.push(CssImport {
                    url: url.as_str().to_string(),
                    media,
                    is_module: url.as_str().contains(".module."),
                    layer: None,
                });
            }
        }

        // Extract URLs (excluding imports we already processed)
        let content_without_imports = self.import_regex.replace_all(content, "");
        for caps in self.url_regex.captures_iter(&content_without_imports) {
            if let Some(url) = caps.get(1) {
                let url_str = url.as_str();
                // Skip data URIs for the main URL list
                let is_data_uri = url_str.starts_with("data:");

                analysis.urls.push(CssUrl {
                    url: url_str.to_string(),
                    property: String::new(), // Would need more context to determine
                    is_data_uri,
                });
            }
        }

        // Extract class names
        for caps in self.class_regex.captures_iter(content) {
            if let Some(class) = caps.get(1) {
                analysis.class_names.insert(class.as_str().to_string());
            }
        }

        // Check if this looks like a CSS module (hashed class names)
        analysis.is_css_module = analysis.class_names.iter().any(|name| {
            // CSS modules typically have hashed suffixes like "_abc123" or "__hash"
            name.contains('_')
                && name
                    .chars()
                    .rev()
                    .take(6)
                    .any(|c| c.is_ascii_alphanumeric())
        });

        // Extract custom properties
        for caps in self.custom_prop_regex.captures_iter(content) {
            if let (Some(name), Some(value)) = (caps.get(1), caps.get(2)) {
                analysis
                    .custom_properties
                    .insert(name.as_str().to_string(), value.as_str().trim().to_string());
            }
        }

        // Extract font faces
        for caps in self.font_face_regex.captures_iter(content) {
            if let Some(block) = caps.get(1)
                && let Some(font_face) = self.parse_font_face(block.as_str())
            {
                analysis.font_faces.push(font_face);
            }
        }

        // Extract keyframe names
        for caps in self.keyframes_regex.captures_iter(content) {
            if let Some(name) = caps.get(1) {
                analysis.keyframes.insert(name.as_str().to_string());
            }
        }

        analysis
    }

    /// Parses a `@font-face` block.
    fn parse_font_face(&self, block: &str) -> Option<FontFace> {
        let family_regex = Regex::new(r#"font-family\s*:\s*["']?([^"';]+)["']?"#).ok()?;
        let src_regex = Regex::new(r"src\s*:\s*([^;]+)").ok()?;
        let weight_regex = Regex::new(r"font-weight\s*:\s*([^;]+)").ok()?;
        let style_regex = Regex::new(r"font-style\s*:\s*([^;]+)").ok()?;

        let family = family_regex
            .captures(block)?
            .get(1)?
            .as_str()
            .trim()
            .to_string();

        let sources: Vec<String> = src_regex
            .captures(block)
            .and_then(|caps| caps.get(1))
            .map_or_else(Vec::new, |src| {
                self.url_regex
                    .captures_iter(src.as_str())
                    .filter_map(|c| c.get(1).map(|m| m.as_str().to_string()))
                    .collect()
            });

        let weight = weight_regex
            .captures(block)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().trim().to_string());

        let style = style_regex
            .captures(block)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().trim().to_string());

        Some(FontFace {
            family,
            sources,
            weight,
            style,
        })
    }
}

/// Beautifies minified CSS by adding proper formatting.
#[must_use]
pub fn beautify(css: &str) -> String {
    let mut result = String::with_capacity(css.len() * 2);
    let mut indent_level = 0;
    let mut in_string = false;
    let mut string_char = ' ';
    let mut prev_char = ' ';

    for ch in css.chars() {
        // Track string state
        if !in_string && (ch == '"' || ch == '\'') {
            in_string = true;
            string_char = ch;
        } else if in_string && ch == string_char && prev_char != '\\' {
            in_string = false;
        }

        if in_string {
            result.push(ch);
            prev_char = ch;
            continue;
        }

        match ch {
            '{' => {
                result.push_str(" {\n");
                indent_level += 1;
                result.push_str(&"  ".repeat(indent_level));
            }
            '}' => {
                indent_level = indent_level.saturating_sub(1);
                result.push('\n');
                result.push_str(&"  ".repeat(indent_level));
                result.push_str("}\n");
                if indent_level == 0 {
                    result.push('\n');
                } else {
                    result.push_str(&"  ".repeat(indent_level));
                }
            }
            ';' => {
                result.push_str(";\n");
                result.push_str(&"  ".repeat(indent_level));
            }
            ':' => {
                result.push_str(": ");
            }
            ',' => {
                result.push_str(", ");
            }
            _ if ch.is_whitespace() => {
                // Collapse multiple whitespace into single space
                if !result.ends_with(' ')
                    && !result.ends_with('\n')
                    && !result.ends_with(':')
                    && !result.is_empty()
                {
                    result.push(' ');
                }
            }
            _ => {
                result.push(ch);
            }
        }

        prev_char = ch;
    }

    // Clean up extra whitespace
    let lines: Vec<&str> = result
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.is_empty() || result.ends_with('\n'))
        .collect();

    lines.join("\n")
}

/// Minifies CSS by removing unnecessary whitespace and comments.
#[must_use]
pub fn minify(css: &str) -> String {
    let mut result = String::with_capacity(css.len());
    let mut in_string = false;
    let mut string_char = ' ';
    let mut in_comment = false;
    let mut prev_char = ' ';
    let mut last_was_space = false;

    let chars: Vec<char> = css.chars().collect();
    let len = chars.len();

    for i in 0..len {
        let ch = chars[i];
        let next_ch = chars.get(i + 1).copied().unwrap_or(' ');

        // Handle comments
        if !in_string && !in_comment && ch == '/' && next_ch == '*' {
            in_comment = true;
            continue;
        }
        if in_comment {
            if ch == '*' && next_ch == '/' {
                in_comment = false;
            }
            prev_char = ch;
            continue;
        }

        // Track string state
        if !in_string && (ch == '"' || ch == '\'') {
            in_string = true;
            string_char = ch;
            result.push(ch);
            prev_char = ch;
            last_was_space = false;
            continue;
        }
        if in_string {
            if ch == string_char && prev_char != '\\' {
                in_string = false;
            }
            result.push(ch);
            prev_char = ch;
            last_was_space = false;
            continue;
        }

        // Handle whitespace
        if ch.is_whitespace() {
            // Keep one space between tokens if needed
            if !last_was_space
                && !result.is_empty()
                && !matches!(
                    result.chars().last(),
                    Some('{' | '}' | ';' | ':' | ',' | '(' | ')')
                )
                && !matches!(next_ch, '{' | '}' | ';' | ':' | ',' | '(' | ')')
            {
                result.push(' ');
                last_was_space = true;
            }
        } else {
            result.push(ch);
            last_was_space = false;
        }

        prev_char = ch;
    }

    result
}

/// Resolves a relative CSS import path against a base path.
#[must_use]
pub fn resolve_import(base_path: &str, import_path: &str) -> String {
    // Handle absolute URLs
    if import_path.starts_with("http://")
        || import_path.starts_with("https://")
        || import_path.starts_with("//")
    {
        return import_path.to_string();
    }

    // Handle absolute paths
    if import_path.starts_with('/') {
        return import_path.to_string();
    }

    // Get the directory of the base path
    let base_dir = base_path.rfind('/').map_or("./", |idx| &base_path[..=idx]);

    // Resolve relative path
    let mut parts: Vec<&str> = base_dir.split('/').filter(|s| !s.is_empty()).collect();

    for segment in import_path.split('/') {
        match segment {
            "." | "" => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(segment),
        }
    }

    if base_dir.starts_with('/') {
        format!("/{}", parts.join("/"))
    } else {
        parts.join("/")
    }
}

/// Extracts all external URLs from CSS that need to be fetched.
#[must_use]
pub fn extract_external_urls(analysis: &CssAnalysis) -> Vec<String> {
    let mut urls = Vec::new();

    // Import URLs
    for import in &analysis.imports {
        if !import.url.starts_with("data:") {
            urls.push(import.url.clone());
        }
    }

    // Resource URLs (fonts, images, etc.)
    for url in &analysis.urls {
        if !url.is_data_uri {
            urls.push(url.url.clone());
        }
    }

    // Font face sources
    for font in &analysis.font_faces {
        for src in &font.sources {
            if !src.starts_with("data:") {
                urls.push(src.clone());
            }
        }
    }

    urls
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_analyze_imports() {
        let analyzer = CssAnalyzer::default();
        let css = r#"
            @import url("reset.css");
            @import 'variables.css';
            @import "print.css" print;
        "#;

        let analysis = analyzer.analyze(css);
        assert_eq!(analysis.imports.len(), 3);
        assert_eq!(analysis.imports[0].url, "reset.css");
        assert_eq!(analysis.imports[2].media, Some("print".to_string()));
    }

    #[test]
    fn test_analyze_urls() {
        let analyzer = CssAnalyzer::default();
        let css = r#"
            .bg { background-image: url('images/bg.png'); }
            .icon { background: url("data:image/svg+xml,..."); }
        "#;

        let analysis = analyzer.analyze(css);
        assert_eq!(analysis.urls.len(), 2);
        assert!(!analysis.urls[0].is_data_uri);
        assert!(analysis.urls[1].is_data_uri);
    }

    #[test]
    fn test_analyze_class_names() {
        let analyzer = CssAnalyzer::default();
        let css = r"
            .container { width: 100%; }
            .header-nav { display: flex; }
            #main { padding: 1rem; }
        ";

        let analysis = analyzer.analyze(css);
        assert!(analysis.class_names.contains("container"));
        assert!(analysis.class_names.contains("header-nav"));
    }

    #[test]
    fn test_analyze_custom_properties() {
        let analyzer = CssAnalyzer::default();
        let css = r"
            :root {
                --primary-color: #007bff;
                --spacing-unit: 8px;
            }
        ";

        let analysis = analyzer.analyze(css);
        assert_eq!(
            analysis.custom_properties.get("--primary-color"),
            Some(&"#007bff".to_string())
        );
    }

    #[test]
    fn test_analyze_font_faces() {
        let analyzer = CssAnalyzer::default();
        let css = r"
            @font-face {
                font-family: 'CustomFont';
                src: url('fonts/custom.woff2') format('woff2');
                font-weight: 400;
            }
        ";

        let analysis = analyzer.analyze(css);
        assert_eq!(analysis.font_faces.len(), 1);
        assert_eq!(analysis.font_faces[0].family, "CustomFont");
        assert!(
            analysis.font_faces[0]
                .sources
                .contains(&"fonts/custom.woff2".to_string())
        );
    }

    #[test]
    fn test_analyze_keyframes() {
        let analyzer = CssAnalyzer::default();
        let css = r"
            @keyframes fadeIn {
                from { opacity: 0; }
                to { opacity: 1; }
            }
            @keyframes slide-in { 0% { transform: translateX(-100%); } }
        ";

        let analysis = analyzer.analyze(css);
        assert!(analysis.keyframes.contains("fadeIn"));
        assert!(analysis.keyframes.contains("slide-in"));
    }

    #[test]
    fn test_beautify() {
        let minified = ".foo{color:red;margin:0}.bar{padding:10px}";
        let beautified = beautify(minified);

        assert!(beautified.contains('\n'));
        assert!(beautified.contains("color: red"));
    }

    #[test]
    fn test_minify() {
        let css = r"
            .foo {
                color: red;
                /* comment */
                margin: 0;
            }
        ";
        let minified = minify(css);

        assert!(!minified.contains('\n'));
        assert!(!minified.contains("comment"));
    }

    #[test]
    fn test_resolve_import_relative() {
        assert_eq!(
            resolve_import("src/styles/main.css", "./reset.css"),
            "src/styles/reset.css"
        );
        assert_eq!(
            resolve_import("src/styles/main.css", "../common.css"),
            "src/common.css"
        );
    }

    #[test]
    fn test_resolve_import_absolute() {
        assert_eq!(
            resolve_import("src/styles/main.css", "/global.css"),
            "/global.css"
        );
        assert_eq!(
            resolve_import("src/styles/main.css", "https://example.com/style.css"),
            "https://example.com/style.css"
        );
    }

    #[test]
    fn test_extract_external_urls() {
        let analyzer = CssAnalyzer::default();
        let css = r#"
            @import "reset.css";
            .bg { background: url('image.png'); }
            .icon { background: url("data:image/svg+xml,..."); }
        "#;

        let analysis = analyzer.analyze(css);
        let urls = extract_external_urls(&analysis);

        assert!(urls.contains(&"reset.css".to_string()));
        assert!(urls.contains(&"image.png".to_string()));
        assert!(!urls.iter().any(|u| u.starts_with("data:")));
    }
}
