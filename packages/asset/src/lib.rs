#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! Static asset capture, path generation, and URL rewriting for web2local.
//!
//! This module provides functionality to:
//! - Generate local paths from URLs (same-origin vs cross-origin)
//! - Rewrite URLs in HTML and CSS for offline use
//! - Parse responsive image sources (srcset, `image-set`)
//! - Track and deduplicate captured assets

use std::collections::BTreeMap;

use md5::{Digest, Md5};
use regex::Regex;
use serde::{Deserialize, Serialize};
use url::Url;

/// Asset capture errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Invalid URL.
    #[error("Invalid URL: {0}")]
    InvalidUrl(#[from] url::ParseError),

    /// Regex compilation error.
    #[error("Regex error: {0}")]
    Regex(#[from] regex::Error),

    /// IO error.
    #[error("IO error: {0}")]
    Io(String),
}

/// Type of captured asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AssetType {
    /// HTML document.
    Html,
    /// CSS stylesheet.
    Css,
    /// JavaScript file.
    JavaScript,
    /// Image file (PNG, JPG, GIF, SVG, WebP, etc.).
    Image,
    /// Font file (WOFF, WOFF2, TTF, OTF, EOT).
    Font,
    /// Media file (video, audio).
    Media,
    /// Other/unknown asset type.
    Other,
}

impl AssetType {
    /// Determines asset type from content type header.
    #[must_use]
    pub fn from_content_type(content_type: &str) -> Self {
        let ct = content_type.to_lowercase();
        let ct = ct.split(';').next().unwrap_or(&ct).trim();

        match ct {
            "text/html" | "application/xhtml+xml" => Self::Html,
            "text/css" => Self::Css,
            "application/javascript" | "text/javascript" | "application/x-javascript" => {
                Self::JavaScript
            }
            _ if ct.starts_with("image/") => Self::Image,
            _ if ct.starts_with("font/")
                || ct == "application/font-woff"
                || ct == "application/font-woff2"
                || ct == "application/vnd.ms-fontobject" =>
            {
                Self::Font
            }
            _ if ct.starts_with("video/") || ct.starts_with("audio/") => Self::Media,
            _ => Self::Other,
        }
    }

    /// Determines asset type from file extension.
    #[must_use]
    pub fn from_extension(ext: &str) -> Self {
        match ext.to_lowercase().as_str() {
            "html" | "htm" | "xhtml" => Self::Html,
            "css" => Self::Css,
            "js" | "mjs" | "cjs" => Self::JavaScript,
            "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" | "avif" | "bmp" => Self::Image,
            "woff" | "woff2" | "ttf" | "otf" | "eot" => Self::Font,
            "mp4" | "webm" | "ogg" | "ogv" | "mp3" | "wav" | "flac" | "aac" | "m4a" | "m4v"
            | "mov" | "avi" | "mkv" => Self::Media,
            _ => Self::Other,
        }
    }

    /// Returns true if this is a text-based asset that can be rewritten.
    #[must_use]
    pub const fn is_text(&self) -> bool {
        matches!(self, Self::Html | Self::Css | Self::JavaScript)
    }

    /// Returns true if this is a binary asset.
    #[must_use]
    pub const fn is_binary(&self) -> bool {
        matches!(self, Self::Image | Self::Font | Self::Media)
    }
}

/// A captured static asset.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapturedAsset {
    /// Original URL of the asset.
    pub url: String,
    /// Local path relative to output directory.
    pub local_path: String,
    /// MIME content type.
    pub content_type: String,
    /// Asset type classification.
    pub asset_type: AssetType,
    /// Size in bytes.
    pub size: usize,
    /// Whether this is the main HTML entrypoint.
    pub is_entrypoint: bool,
    /// Content as text (for HTML/CSS/JS).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_text: Option<String>,
    /// Content as bytes (for binary assets).
    #[serde(skip)]
    pub content_bytes: Option<Vec<u8>>,
}

impl CapturedAsset {
    /// Creates a new text asset.
    #[must_use]
    pub fn new_text(
        url: String,
        local_path: String,
        content_type: String,
        content: String,
        is_entrypoint: bool,
    ) -> Self {
        let size = content.len();
        let asset_type = AssetType::from_content_type(&content_type);
        Self {
            url,
            local_path,
            content_type,
            asset_type,
            size,
            is_entrypoint,
            content_text: Some(content),
            content_bytes: None,
        }
    }

    /// Creates a new binary asset.
    #[must_use]
    pub fn new_binary(
        url: String,
        local_path: String,
        content_type: String,
        content: Vec<u8>,
        is_entrypoint: bool,
    ) -> Self {
        let size = content.len();
        let asset_type = AssetType::from_content_type(&content_type);
        Self {
            url,
            local_path,
            content_type,
            asset_type,
            size,
            is_entrypoint,
            content_text: None,
            content_bytes: Some(content),
        }
    }

    /// Gets the content as bytes, regardless of storage format.
    #[must_use]
    pub fn as_bytes(&self) -> Option<Vec<u8>> {
        self.content_bytes.as_ref().map_or_else(
            || self.content_text.as_ref().map(|s| s.as_bytes().to_vec()),
            |bytes| Some(bytes.clone()),
        )
    }
}

/// Configuration for static asset capture.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)]
pub struct StaticCaptureConfig {
    /// Maximum file size to download (bytes).
    pub max_file_size: usize,
    /// Whether to capture HTML documents.
    pub capture_html: bool,
    /// Whether to capture CSS stylesheets.
    pub capture_css: bool,
    /// Whether to capture JavaScript files.
    pub capture_js: bool,
    /// Whether to capture images.
    pub capture_images: bool,
    /// Whether to capture fonts.
    pub capture_fonts: bool,
    /// Whether to capture media (video/audio).
    pub capture_media: bool,
    /// Whether to capture cross-origin/external assets.
    pub capture_external: bool,
}

impl Default for StaticCaptureConfig {
    fn default() -> Self {
        Self {
            max_file_size: 50 * 1024 * 1024, // 50MB
            capture_html: true,
            capture_css: true,
            capture_js: true,
            capture_images: true,
            capture_fonts: true,
            capture_media: false, // Large files, opt-in
            capture_external: true,
        }
    }
}

impl StaticCaptureConfig {
    /// Creates a new config with default settings.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns whether to capture an asset of the given type.
    #[must_use]
    pub const fn should_capture(&self, asset_type: AssetType) -> bool {
        match asset_type {
            AssetType::Html => self.capture_html,
            AssetType::Css => self.capture_css,
            AssetType::JavaScript => self.capture_js,
            AssetType::Image => self.capture_images,
            AssetType::Font => self.capture_fonts,
            AssetType::Media => self.capture_media,
            AssetType::Other => true,
        }
    }
}

/// Statistics about captured assets.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CaptureStats {
    /// Total number of assets captured.
    pub total_assets: usize,
    /// Total bytes downloaded.
    pub total_bytes: usize,
    /// Assets by type.
    pub by_type: BTreeMap<String, TypeStats>,
}

/// Statistics for a single asset type.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TypeStats {
    /// Number of assets of this type.
    pub count: usize,
    /// Total bytes for this type.
    pub bytes: usize,
}

// ============================================================================
// PATH GENERATION
// ============================================================================

/// Extracts the base domain from a host, removing www. prefix.
#[must_use]
pub fn get_base_domain(host: &str) -> String {
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

/// Checks if a URL is same-origin as the base URL.
#[must_use]
pub fn is_same_origin(url: &Url, base: &Url) -> bool {
    url.origin() == base.origin()
}

/// Generates a local path from a URL.
///
/// - Same-origin assets: preserve the path (e.g., `/js/app.js` → `js/app.js`)
/// - Cross-origin assets: `_ext/<origin>/<path>`
///
/// # Errors
///
/// Returns an error if the URL cannot be parsed.
pub fn url_to_local_path(url: &str, base_url: &str) -> Result<String, Error> {
    let url_obj = Url::parse(url)?;
    let base_obj = Url::parse(base_url)?;

    if is_same_origin(&url_obj, &base_obj) {
        // Same origin: preserve pathname
        let mut path = url_obj.path().to_string();

        // Handle root path
        if path == "/" || path.is_empty() {
            path = "/index.html".to_string();
        }

        // Add index.html for directory paths
        if path.ends_with('/') {
            path.push_str("index.html");
        }

        // Remove leading slash
        Ok(path.trim_start_matches('/').to_string())
    } else {
        // Cross-origin: _ext/<host>/<path>
        let host = url_obj.host_str().unwrap_or("unknown");
        let mut path = url_obj.path().to_string();

        // Handle root path
        if path == "/" || path.is_empty() {
            path = "/index.html".to_string();
        }

        // Add index.html for directory paths
        if path.ends_with('/') {
            path.push_str("index.html");
        }

        // Remove leading slash from path
        let clean_path = path.trim_start_matches('/');

        Ok(format!("_ext/{host}/{clean_path}"))
    }
}

/// Generates a local path for a URL with hash-based deduplication for collisions.
///
/// This version adds a short hash prefix when the same filename might
/// come from different paths.
#[must_use]
pub fn url_to_local_path_with_hash(url: &str, base_url: &str) -> String {
    url_to_local_path(url, base_url).unwrap_or_else(|_| {
        // Fallback: use hash-based name in _ext/
        let mut hasher = Md5::new();
        hasher.update(url.as_bytes());
        let hash = format!("{:x}", hasher.finalize());
        let short_hash = &hash[..12];

        // Try to extract filename from URL
        let filename = url
            .rsplit('/')
            .next()
            .and_then(|s| s.split('?').next())
            .unwrap_or("file");

        // Sanitize filename
        let safe_name: String = filename
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '.' || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();

        format!("_ext/_hashed/{short_hash}_{safe_name}")
    })
}

/// Gets the file extension from a URL path.
#[must_use]
pub fn get_extension_from_url(url: &str) -> Option<String> {
    Url::parse(url)
        .ok()
        .and_then(|u| {
            u.path()
                .rsplit('/')
                .next()
                .and_then(|f| f.rsplit('.').next())
                .map(str::to_lowercase)
        })
        .filter(|e| !e.is_empty() && e.len() <= 10)
}

// ============================================================================
// URL REWRITING - HTML
// ============================================================================

/// Rewrites URLs in HTML content to use local paths.
///
/// Handles:
/// - `src` attributes (scripts, images, iframes)
/// - `href` attributes (links, stylesheets)
/// - `srcset` attributes (responsive images)
/// - `data-src` and other common lazy-load attributes
///
/// # Arguments
///
/// * `html` - The HTML content to rewrite
/// * `base_url` - The base URL of the document
#[must_use]
pub fn rewrite_html_urls(html: &str, base_url: &str) -> String {
    let Ok(base_obj) = Url::parse(base_url) else {
        return html.to_string();
    };

    let base_domain = get_base_domain(base_obj.host_str().unwrap_or(""));

    let mut result = html.to_string();

    // Rewrite full URLs matching the base origin to relative paths
    // e.g., https://www.example.com/foo/bar -> /foo/bar
    let origin_pattern = format!(
        r#"https?://(www\.)?{}(/[^"'\s<>]*)"#,
        regex::escape(&base_domain)
    );
    if let Ok(re) = Regex::new(&origin_pattern) {
        result = re
            .replace_all(&result, |caps: &regex::Captures| {
                caps.get(2).map_or("/", |m| m.as_str()).to_string()
            })
            .to_string();
    }

    // Rewrite CDN subdomain URLs to use _ext/ prefix
    // e.g., https://cdn.example.com/images/foo.jpg -> /_ext/cdn.example.com/images/foo.jpg
    let subdomains = [
        "cdn", "static", "assets", "images", "media", "fonts", "js", "css",
    ];
    for subdomain in subdomains {
        let pattern = format!(
            r#"https?://{subdomain}\.{}(/[^"'\s<>]*)"#,
            regex::escape(&base_domain)
        );
        if let Ok(re) = Regex::new(&pattern) {
            let replacement = format!("/_ext/{subdomain}.{base_domain}$1");
            result = re.replace_all(&result, replacement.as_str()).to_string();
        }
    }

    // Rewrite protocol-relative URLs (//example.com/...)
    let protocol_relative = format!(r#"//(www\.)?{}(/[^"'\s<>]*)"#, regex::escape(&base_domain));
    if let Ok(re) = Regex::new(&protocol_relative) {
        result = re
            .replace_all(&result, |caps: &regex::Captures| {
                caps.get(2).map_or("/", |m| m.as_str()).to_string()
            })
            .to_string();
    }

    // Handle external URLs - rewrite to _ext/<host>/<path>
    // This handles truly external resources like CDNs, Google Fonts, etc.
    let external_pattern =
        r#"(src|href|data-src|data-href)=(["'])https?://([^/"'\s]+)(/[^"'\s]*)(["'])"#;
    if let Ok(re) = Regex::new(external_pattern) {
        result = re
            .replace_all(&result, |caps: &regex::Captures| {
                let attr = caps.get(1).map_or("src", |m| m.as_str());
                let quote = caps.get(2).map_or("\"", |m| m.as_str());
                let host = caps.get(3).map_or("", |m| m.as_str());
                let path = caps.get(4).map_or("/", |m| m.as_str());

                // Skip if this is the base origin (already handled)
                if host.ends_with(&base_domain) || host == base_domain {
                    return format!("{attr}={quote}{path}{quote}");
                }

                format!("{attr}={quote}/_ext/{host}{path}{quote}")
            })
            .to_string();
    }

    result
}

/// Rewrites srcset attribute values to use local paths.
#[must_use]
pub fn rewrite_srcset(srcset: &str, base_url: &str) -> String {
    let urls = parse_srcset(srcset);
    let Ok(base_obj) = Url::parse(base_url) else {
        return srcset.to_string();
    };

    let mut result = srcset.to_string();

    for url in urls {
        if url.starts_with("data:") {
            continue;
        }

        // Resolve relative URL
        let absolute_url = if url.starts_with("http://") || url.starts_with("https://") {
            url.clone()
        } else if url.starts_with("//") {
            format!("{}:{}", base_obj.scheme(), url)
        } else {
            base_obj
                .join(&url)
                .map_or_else(|_| url.clone(), |u| u.to_string())
        };

        if let Ok(local_path) = url_to_local_path(&absolute_url, base_url) {
            result = result.replace(&url, &format!("/{local_path}"));
        }
    }

    result
}

// ============================================================================
// URL REWRITING - CSS
// ============================================================================

/// Rewrites URLs in CSS content to use local paths.
///
/// Handles:
/// - `url(...)` references
/// - `@import` statements
///
/// # Arguments
///
/// * `css` - The CSS content to rewrite
/// * `css_url` - The URL of the CSS file (for resolving relative URLs)
/// * `base_url` - The base URL of the site
#[must_use]
pub fn rewrite_css_urls(css: &str, css_url: &str, base_url: &str) -> String {
    let Ok(css_obj) = Url::parse(css_url) else {
        return css.to_string();
    };

    let mut result = css.to_string();

    // Rewrite url() references
    let url_pattern = r#"url\s*\(\s*["']?([^"')]+)["']?\s*\)"#;
    if let Ok(re) = Regex::new(url_pattern) {
        result = re
            .replace_all(&result, |caps: &regex::Captures| {
                let url = caps.get(1).map_or("", |m| m.as_str());

                // Skip data URIs
                if url.starts_with("data:") {
                    return caps.get(0).map_or("", |m| m.as_str()).to_string();
                }

                // Resolve relative URL against CSS file location
                let absolute_url = if url.starts_with("http://") || url.starts_with("https://") {
                    url.to_string()
                } else if url.starts_with("//") {
                    format!("{}:{}", css_obj.scheme(), url)
                } else {
                    css_obj
                        .join(url)
                        .map_or_else(|_| url.to_string(), |u| u.to_string())
                };

                url_to_local_path(&absolute_url, base_url).map_or_else(
                    |_| caps.get(0).map_or("", |m| m.as_str()).to_string(),
                    |local_path| format!("url(\"/{local_path}\")"),
                )
            })
            .to_string();
    }

    // Rewrite @import statements
    let import_pattern = r#"@import\s+(?:url\s*\(\s*)?["']([^"']+)["']\s*\)?"#;
    if let Ok(re) = Regex::new(import_pattern) {
        result = re
            .replace_all(&result, |caps: &regex::Captures| {
                let url = caps.get(1).map_or("", |m| m.as_str());

                // Skip data URIs
                if url.starts_with("data:") {
                    return caps.get(0).map_or("", |m| m.as_str()).to_string();
                }

                // Resolve relative URL
                let absolute_url = if url.starts_with("http://") || url.starts_with("https://") {
                    url.to_string()
                } else {
                    css_obj
                        .join(url)
                        .map_or_else(|_| url.to_string(), |u| u.to_string())
                };

                url_to_local_path(&absolute_url, base_url).map_or_else(
                    |_| caps.get(0).map_or("", |m| m.as_str()).to_string(),
                    |local_path| format!("@import \"/{local_path}\""),
                )
            })
            .to_string();
    }

    result
}

// ============================================================================
// RESPONSIVE IMAGE PARSING
// ============================================================================

/// Parses a srcset attribute value and extracts all URLs.
///
/// Handles both width descriptors (240w) and pixel density descriptors (2x).
///
/// # Examples
///
/// ```
/// use web2local_asset::parse_srcset;
///
/// let urls = parse_srcset("/img/foo-240.webp 240w, /img/foo-540.webp 540w");
/// assert_eq!(urls, vec!["/img/foo-240.webp", "/img/foo-540.webp"]);
/// ```
#[must_use]
pub fn parse_srcset(srcset: &str) -> Vec<String> {
    if srcset.trim().is_empty() {
        return Vec::new();
    }

    // Pre-compile regex for data URL detection
    let data_url_end_re = Regex::new(r"^\s+\d+(?:\.\d+)?[wx]\s*(?:,|$)").ok();

    let mut urls = Vec::new();
    let mut i = 0;
    let chars: Vec<char> = srcset.chars().collect();
    let len = chars.len();

    while i < len {
        // Skip leading whitespace
        while i < len && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }

        // Check if this is a data: URL (skip it entirely)
        let remaining: String = chars[i..].iter().collect();
        if remaining.starts_with("data:") {
            // Skip data: URLs - find the next entry
            while i < len {
                if chars[i].is_whitespace() {
                    let rest: String = chars[i..].iter().collect();
                    // Look for pattern: whitespace + descriptor (digits + w/x)
                    if let Some(ref re) = data_url_end_re
                        && let Some(caps) = re.find(&rest)
                    {
                        i += caps.end();
                        break;
                    }
                }
                i += 1;
            }
            continue;
        }

        // Extract URL (until whitespace or comma)
        let mut url = String::new();
        while i < len && !chars[i].is_whitespace() && chars[i] != ',' {
            url.push(chars[i]);
            i += 1;
        }

        if !url.is_empty() {
            urls.push(url);
        }

        // Skip whitespace
        while i < len && chars[i].is_whitespace() {
            i += 1;
        }

        // Skip optional descriptor (e.g., "240w", "2x", "1.5x")
        if i < len && (chars[i].is_ascii_digit() || chars[i] == '.') {
            while i < len && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            if i < len && (chars[i] == 'w' || chars[i] == 'x' || chars[i] == 'W' || chars[i] == 'X')
            {
                i += 1;
            }
        }

        // Skip whitespace and comma
        while i < len && (chars[i].is_whitespace() || chars[i] == ',') {
            i += 1;
        }
    }

    urls
}

/// Parses CSS `image-set()` function and extracts all URLs.
///
/// Handles both standard `image-set()` and `-webkit-image-set()`.
#[must_use]
pub fn parse_image_set(css: &str) -> Vec<String> {
    if css.trim().is_empty() {
        return Vec::new();
    }

    let mut urls = Vec::new();

    // Match url() functions within image-set
    let url_pattern = Regex::new(r#"url\s*\(\s*["']?([^"')\s]+)["']?\s*\)"#);
    if let Ok(re) = url_pattern {
        for caps in re.captures_iter(css) {
            if let Some(url) = caps.get(1) {
                let url_str = url.as_str();
                if !url_str.starts_with("data:") {
                    urls.push(url_str.to_string());
                }
            }
        }
    }

    // Also handle bare strings (without url()) which some browsers support
    // Format: "image.webp" 1x, "image@2x.webp" 2x
    let bare_string_pattern = Regex::new(r#"["']([^"']+\.[a-z0-9]+)["']\s+\d+x"#);
    if let Ok(re) = bare_string_pattern {
        for caps in re.captures_iter(css) {
            if let Some(url) = caps.get(1) {
                let url_str = url.as_str();
                if !url_str.starts_with("data:") && !urls.contains(&url_str.to_string()) {
                    urls.push(url_str.to_string());
                }
            }
        }
    }

    urls
}

/// Extracts all responsive image URLs from HTML content.
///
/// Finds URLs in:
/// - `<img srcset="...">`
/// - `<source srcset="...">` (in `<picture>` elements)
/// - `<source src="...">` (in `<video>` and `<audio>` elements)
/// - `<style>` tags containing `image-set()`
#[must_use]
pub fn extract_responsive_urls_from_html(html: &str, base_url: &str) -> Vec<String> {
    let Ok(base_obj) = Url::parse(base_url) else {
        return Vec::new();
    };

    let mut urls = Vec::new();

    // Extract srcset attributes
    let srcset_pattern = Regex::new(r#"srcset\s*=\s*["']([^"']+)["']"#);
    if let Ok(re) = srcset_pattern {
        for caps in re.captures_iter(html) {
            if let Some(srcset) = caps.get(1) {
                let srcset_urls = parse_srcset(srcset.as_str());
                for url in srcset_urls {
                    if let Some(absolute) = resolve_url(&url, &base_obj)
                        && !urls.contains(&absolute)
                    {
                        urls.push(absolute);
                    }
                }
            }
        }
    }

    // Extract src from <source> elements
    let source_src_pattern = Regex::new(r#"<source[^>]+src\s*=\s*["']([^"']+)["']"#);
    if let Ok(re) = source_src_pattern {
        for caps in re.captures_iter(html) {
            if let Some(src) = caps.get(1) {
                let url = src.as_str();
                if !url.starts_with("data:")
                    && let Some(absolute) = resolve_url(url, &base_obj)
                    && !urls.contains(&absolute)
                {
                    urls.push(absolute);
                }
            }
        }
    }

    // Extract image-set() from inline <style> tags
    let style_pattern = Regex::new(r"<style[^>]*>([\s\S]*?)</style>");
    if let Ok(re) = style_pattern {
        for caps in re.captures_iter(html) {
            if let Some(style_content) = caps.get(1) {
                let css_urls = extract_image_set_urls_from_css(style_content.as_str(), base_url);
                for url in css_urls {
                    if !urls.contains(&url) {
                        urls.push(url);
                    }
                }
            }
        }
    }

    urls
}

/// Extracts all `image-set()` URLs from CSS content.
#[must_use]
pub fn extract_image_set_urls_from_css(css: &str, base_url: &str) -> Vec<String> {
    let Ok(base_obj) = Url::parse(base_url) else {
        return Vec::new();
    };

    let mut urls = Vec::new();

    // Match image-set() and -webkit-image-set()
    let image_set_pattern = Regex::new(r"(?:-webkit-)?image-set\s*\(([^;{}]+)\)");
    if let Ok(re) = image_set_pattern {
        for caps in re.captures_iter(css) {
            if let Some(content) = caps.get(0) {
                let image_set_urls = parse_image_set(content.as_str());
                for url in image_set_urls {
                    if let Some(absolute) = resolve_url(&url, &base_obj)
                        && !urls.contains(&absolute)
                    {
                        urls.push(absolute);
                    }
                }
            }
        }
    }

    urls
}

/// Resolves a potentially relative URL against a base URL.
fn resolve_url(url: &str, base: &Url) -> Option<String> {
    if url.starts_with("data:") {
        return None;
    }

    if url.starts_with("http://") || url.starts_with("https://") {
        return Some(url.to_string());
    }

    if url.starts_with("//") {
        return Some(format!("{}:{}", base.scheme(), url));
    }

    base.join(url).ok().map(|u| u.to_string())
}

// ============================================================================
// ASSET TRACKER
// ============================================================================

/// Tracks captured assets and prevents duplicates.
#[derive(Debug, Default)]
pub struct AssetTracker {
    /// Map of URL to captured asset.
    assets: BTreeMap<String, CapturedAsset>,
    /// Set of URLs that have been downloaded.
    downloaded_urls: std::collections::BTreeSet<String>,
}

impl AssetTracker {
    /// Creates a new asset tracker.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns true if the URL has already been downloaded.
    #[must_use]
    pub fn is_downloaded(&self, url: &str) -> bool {
        self.downloaded_urls.contains(url)
    }

    /// Marks a URL as downloaded.
    pub fn mark_downloaded(&mut self, url: &str) {
        self.downloaded_urls.insert(url.to_string());
    }

    /// Adds a captured asset.
    pub fn add_asset(&mut self, asset: CapturedAsset) {
        self.downloaded_urls.insert(asset.url.clone());
        self.assets.insert(asset.url.clone(), asset);
    }

    /// Gets all captured assets.
    #[must_use]
    pub fn get_assets(&self) -> Vec<&CapturedAsset> {
        self.assets.values().collect()
    }

    /// Gets a captured asset by URL.
    #[must_use]
    pub fn get_asset(&self, url: &str) -> Option<&CapturedAsset> {
        self.assets.get(url)
    }

    /// Returns the number of captured assets.
    #[must_use]
    pub fn len(&self) -> usize {
        self.assets.len()
    }

    /// Returns true if no assets have been captured.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.assets.is_empty()
    }

    /// Computes capture statistics.
    #[must_use]
    pub fn compute_stats(&self) -> CaptureStats {
        let mut stats = CaptureStats::default();

        for asset in self.assets.values() {
            stats.total_assets += 1;
            stats.total_bytes += asset.size;

            let type_name = format!("{:?}", asset.asset_type);
            let entry = stats.by_type.entry(type_name).or_default();
            entry.count += 1;
            entry.bytes += asset.size;
        }

        stats
    }

    /// Builds a map of original URLs to local paths.
    #[must_use]
    pub fn build_url_map(&self) -> BTreeMap<String, String> {
        self.assets
            .iter()
            .map(|(url, asset)| (url.clone(), asset.local_path.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_asset_type_from_content_type() {
        assert_eq!(AssetType::from_content_type("text/html"), AssetType::Html);
        assert_eq!(AssetType::from_content_type("text/css"), AssetType::Css);
        assert_eq!(
            AssetType::from_content_type("application/javascript"),
            AssetType::JavaScript
        );
        assert_eq!(AssetType::from_content_type("image/png"), AssetType::Image);
        assert_eq!(AssetType::from_content_type("font/woff2"), AssetType::Font);
        assert_eq!(AssetType::from_content_type("video/mp4"), AssetType::Media);
    }

    #[test]
    fn test_asset_type_from_extension() {
        assert_eq!(AssetType::from_extension("html"), AssetType::Html);
        assert_eq!(AssetType::from_extension("css"), AssetType::Css);
        assert_eq!(AssetType::from_extension("js"), AssetType::JavaScript);
        assert_eq!(AssetType::from_extension("png"), AssetType::Image);
        assert_eq!(AssetType::from_extension("woff2"), AssetType::Font);
        assert_eq!(AssetType::from_extension("mp4"), AssetType::Media);
    }

    #[test]
    fn test_url_to_local_path_same_origin() {
        let base = "https://example.com/";

        assert_eq!(
            url_to_local_path("https://example.com/js/app.js", base).unwrap(),
            "js/app.js"
        );
        assert_eq!(
            url_to_local_path("https://example.com/css/main.css", base).unwrap(),
            "css/main.css"
        );
        assert_eq!(
            url_to_local_path("https://example.com/", base).unwrap(),
            "index.html"
        );
    }

    #[test]
    fn test_url_to_local_path_cross_origin() {
        let base = "https://example.com/";

        assert_eq!(
            url_to_local_path("https://cdn.other.com/images/logo.png", base).unwrap(),
            "_ext/cdn.other.com/images/logo.png"
        );
        assert_eq!(
            url_to_local_path("https://fonts.googleapis.com/css", base).unwrap(),
            "_ext/fonts.googleapis.com/css"
        );

        // Directory paths should get index.html appended
        assert_eq!(
            url_to_local_path("https://cdn.other.com/public/", base).unwrap(),
            "_ext/cdn.other.com/public/index.html"
        );
        assert_eq!(
            url_to_local_path("https://cdn.other.com/", base).unwrap(),
            "_ext/cdn.other.com/index.html"
        );
    }

    #[test]
    fn test_parse_srcset() {
        let srcset = "/img/foo-240.webp 240w, /img/foo-540.webp 540w";
        let urls = parse_srcset(srcset);
        assert_eq!(urls, vec!["/img/foo-240.webp", "/img/foo-540.webp"]);

        let srcset_2x = "/img/logo.png 1x, /img/logo@2x.png 2x";
        let urls_2x = parse_srcset(srcset_2x);
        assert_eq!(urls_2x, vec!["/img/logo.png", "/img/logo@2x.png"]);
    }

    #[test]
    fn test_parse_image_set() {
        let css = "image-set(url('foo.webp') 1x, url('foo@2x.webp') 2x)";
        let urls = parse_image_set(css);
        assert_eq!(urls, vec!["foo.webp", "foo@2x.webp"]);
    }

    #[test]
    fn test_rewrite_html_urls() {
        let html = r#"<img src="https://example.com/img/logo.png">"#;
        let base = "https://example.com/";
        let rewritten = rewrite_html_urls(html, base);
        assert!(
            rewritten.contains("/img/logo.png"),
            "Should contain path. Got: {rewritten}"
        );
        assert!(
            !rewritten.contains("https://example.com/img"),
            "Should not contain full URL. Got: {rewritten}"
        );

        // Test external URL rewriting
        let html_ext = r#"<img src="https://cdn.other.com/logo.png">"#;
        let rewritten_ext = rewrite_html_urls(html_ext, base);
        assert!(
            rewritten_ext.contains("/_ext/cdn.other.com/logo.png"),
            "Should rewrite external URL. Got: {rewritten_ext}"
        );
    }

    #[test]
    fn test_rewrite_css_urls() {
        let css = r".bg { background: url('../images/bg.png'); }";
        let css_url = "https://example.com/css/main.css";
        let base = "https://example.com/";
        let rewritten = rewrite_css_urls(css, css_url, base);
        assert!(rewritten.contains("url(\"/images/bg.png\")"));
    }

    #[test]
    fn test_asset_tracker() {
        let mut tracker = AssetTracker::new();

        let asset = CapturedAsset::new_text(
            "https://example.com/style.css".to_string(),
            "style.css".to_string(),
            "text/css".to_string(),
            ".foo { color: red; }".to_string(),
            false,
        );

        tracker.add_asset(asset);

        assert!(tracker.is_downloaded("https://example.com/style.css"));
        assert!(!tracker.is_downloaded("https://example.com/other.css"));
        assert_eq!(tracker.len(), 1);

        let stats = tracker.compute_stats();
        assert_eq!(stats.total_assets, 1);
    }

    #[test]
    fn test_get_base_domain() {
        assert_eq!(get_base_domain("www.example.com"), "example.com");
        assert_eq!(get_base_domain("example.com"), "example.com");
        assert_eq!(get_base_domain("cdn.example.com"), "cdn.example.com");
    }
}
