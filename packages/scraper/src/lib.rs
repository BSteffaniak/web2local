#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! HTML scraping and bundle URL extraction for web2local.
//!
//! Scrapes HTML pages to find JavaScript and CSS bundles, then discovers
//! their associated source maps.

use scraper::{Html, Selector};
use url::Url;
use web2local_http::{Error as HttpError, HttpClient};
use web2local_sourcemap::{SourceMap, find_source_map_url, is_data_uri};

/// Scraper errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// HTTP request error.
    #[error("HTTP error: {0}")]
    Http(#[from] HttpError),

    /// URL parsing error.
    #[error("Invalid URL: {0}")]
    Url(#[from] url::ParseError),

    /// Source map parsing error.
    #[error("Source map error: {0}")]
    SourceMap(#[from] web2local_sourcemap::Error),

    /// CSS selector parsing error.
    #[error("Invalid CSS selector: {0}")]
    Selector(String),
}

/// The type of bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleKind {
    /// JavaScript bundle.
    JavaScript,
    /// CSS stylesheet.
    Css,
}

/// Information about a discovered bundle.
#[derive(Debug, Clone)]
pub struct BundleInfo {
    /// The URL of the bundle.
    pub url: String,

    /// The type of bundle.
    pub kind: BundleKind,

    /// The source map URL, if discovered.
    pub source_map_url: Option<String>,

    /// The source map content, if it was inline (data URI).
    pub source_map: Option<SourceMap>,

    /// The bundle content (minified JS/CSS).
    /// Used for saving bundles without source maps as fallback.
    pub bundle_content: Option<String>,
}

/// A scraper for discovering bundles and source maps from web pages.
pub struct Scraper {
    client: HttpClient,
}

impl Scraper {
    /// Creates a new scraper with the given HTTP client.
    #[must_use]
    pub const fn new(client: HttpClient) -> Self {
        Self { client }
    }

    /// Creates a new scraper with a default HTTP client.
    #[must_use]
    pub fn with_defaults() -> Self {
        Self::new(HttpClient::with_defaults())
    }

    /// Returns a reference to the underlying HTTP client.
    #[must_use]
    pub const fn client(&self) -> &HttpClient {
        &self.client
    }

    /// Scrapes a page URL to discover all bundles and their source maps.
    ///
    /// # Errors
    ///
    /// * If the HTTP request fails
    /// * If URL parsing fails
    pub async fn scrape_page(&self, page_url: &str) -> Result<Vec<BundleInfo>, Error> {
        let html = self.client.fetch_text(page_url).await?;
        let base_url = Url::parse(page_url)?;

        let mut bundles = Vec::new();

        // Extract script URLs
        let script_urls = extract_script_urls(&html, &base_url)?;
        for url in script_urls {
            let bundle = self.discover_bundle(&url, BundleKind::JavaScript).await?;
            bundles.push(bundle);
        }

        // Extract stylesheet URLs
        let css_urls = extract_stylesheet_urls(&html, &base_url)?;
        for url in css_urls {
            let bundle = self.discover_bundle(&url, BundleKind::Css).await?;
            bundles.push(bundle);
        }

        Ok(bundles)
    }

    /// Discovers source map information for a single bundle URL.
    ///
    /// # Errors
    ///
    /// * If the HTTP request fails
    /// * If source map parsing fails
    pub async fn discover_bundle(&self, url: &str, kind: BundleKind) -> Result<BundleInfo, Error> {
        let response = self.client.fetch(url).await?;
        let content = response.body.clone();

        // Try to find sourceMappingURL in the content
        let source_map_url = find_source_map_url(&content);

        // If there's a SourceMap header, use that instead
        let source_map_url = source_map_url.or_else(|| {
            response
                .headers
                .get("sourcemap")
                .or_else(|| response.headers.get("x-sourcemap"))
                .cloned()
        });

        let (resolved_url, source_map) = if let Some(ref map_url) = source_map_url {
            if is_data_uri(map_url) {
                // Inline source map
                let map = SourceMap::from_data_uri(map_url)?;
                (Some(map_url.clone()), Some(map))
            } else {
                // External source map - resolve relative URL
                let resolved = HttpClient::resolve_url(url, map_url)?;
                (Some(resolved), None)
            }
        } else {
            (None, None)
        };

        Ok(BundleInfo {
            url: url.to_string(),
            kind,
            source_map_url: resolved_url,
            source_map,
            bundle_content: Some(content),
        })
    }

    /// Fetches and parses a source map from a URL.
    ///
    /// # Errors
    ///
    /// * If the HTTP request fails
    /// * If source map parsing fails
    pub async fn fetch_source_map(&self, url: &str) -> Result<SourceMap, Error> {
        if is_data_uri(url) {
            Ok(SourceMap::from_data_uri(url)?)
        } else {
            let content = self.client.fetch_text(url).await?;
            Ok(SourceMap::parse(&content)?)
        }
    }
}

/// Extracts script URLs from HTML.
fn extract_script_urls(html: &str, base_url: &Url) -> Result<Vec<String>, Error> {
    let document = Html::parse_document(html);

    // script[src]
    let script_selector =
        Selector::parse("script[src]").map_err(|e| Error::Selector(format!("{e:?}")))?;

    // link[rel="modulepreload"]
    let modulepreload_selector = Selector::parse("link[rel=\"modulepreload\"][href]")
        .map_err(|e| Error::Selector(format!("{e:?}")))?;

    let mut urls = Vec::new();

    // Regular scripts
    for element in document.select(&script_selector) {
        if let Some(src) = element.value().attr("src")
            && let Ok(resolved) = base_url.join(src)
        {
            urls.push(resolved.to_string());
        }
    }

    // Module preloads
    for element in document.select(&modulepreload_selector) {
        if let Some(href) = element.value().attr("href")
            && let Ok(resolved) = base_url.join(href)
        {
            urls.push(resolved.to_string());
        }
    }

    Ok(urls)
}

/// Extracts stylesheet URLs from HTML.
fn extract_stylesheet_urls(html: &str, base_url: &Url) -> Result<Vec<String>, Error> {
    let document = Html::parse_document(html);

    let selector = Selector::parse("link[rel=\"stylesheet\"][href]")
        .map_err(|e| Error::Selector(format!("{e:?}")))?;

    let mut urls = Vec::new();

    for element in document.select(&selector) {
        if let Some(href) = element.value().attr("href")
            && let Ok(resolved) = base_url.join(href)
        {
            urls.push(resolved.to_string());
        }
    }

    Ok(urls)
}

/// Extracts the filename from a URL for display purposes.
#[must_use]
pub fn url_filename(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    parsed
        .path_segments()?
        .filter(|s| !s.is_empty())
        .next_back()
        .map(String::from)
}

/// Gets a meaningful bundle name from a URL for organizing output.
///
/// Examples:
/// - `/navigation/index-C4LR0b0Z.js` -> `"navigation"`
/// - `/assets/bundle.js` -> `"assets"`
/// - `/bundle.js` -> `"bundle"`
#[must_use]
pub fn get_bundle_name(bundle_url: &str) -> String {
    let Ok(parsed) = Url::parse(bundle_url) else {
        return "bundle".to_string();
    };

    let path_parts: Vec<_> = parsed
        .path_segments()
        .map(|s| s.filter(|seg| !seg.is_empty()).collect())
        .unwrap_or_default();

    if path_parts.len() > 1 {
        // Use parent directory name
        path_parts[path_parts.len() - 2].to_string()
    } else if let Some(filename) = path_parts.last() {
        // Fallback: filename without hash and extension
        // Remove hash suffixes like "-C4LR0b0Z" or "_abc123" before extension
        let without_ext = filename
            .strip_suffix(".js")
            .or_else(|| filename.strip_suffix(".css"))
            .or_else(|| filename.strip_suffix(".mjs"))
            .unwrap_or(filename);

        // Try to remove hash suffix (typically 6-12 alphanumeric chars after - or _)
        if let Some(pos) = without_ext.rfind(['-', '_']) {
            let suffix = &without_ext[pos + 1..];
            // Check if suffix looks like a hash (alphanumeric, 6+ chars)
            if suffix.len() >= 6 && suffix.chars().all(|c| c.is_ascii_alphanumeric()) {
                return without_ext[..pos].to_string();
            }
        }
        without_ext.to_string()
    } else {
        "bundle".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_script_urls() {
        let html = r#"
            <!DOCTYPE html>
            <html>
            <head>
                <script src="/js/vendor.js"></script>
                <script src="https://cdn.example.com/lib.js"></script>
                <link rel="modulepreload" href="/js/app.js">
            </head>
            <body>
                <script src="main.js"></script>
            </body>
            </html>
        "#;

        let base = Url::parse("https://example.com/page/").unwrap();
        let urls = extract_script_urls(html, &base).unwrap();

        assert_eq!(urls.len(), 4);
        assert!(urls.contains(&"https://example.com/js/vendor.js".to_string()));
        assert!(urls.contains(&"https://cdn.example.com/lib.js".to_string()));
        assert!(urls.contains(&"https://example.com/js/app.js".to_string()));
        assert!(urls.contains(&"https://example.com/page/main.js".to_string()));
    }

    #[test]
    fn test_extract_stylesheet_urls() {
        let html = r#"
            <!DOCTYPE html>
            <html>
            <head>
                <link rel="stylesheet" href="/css/main.css">
                <link rel="stylesheet" href="styles.css">
            </head>
            </html>
        "#;

        let base = Url::parse("https://example.com/app/").unwrap();
        let urls = extract_stylesheet_urls(html, &base).unwrap();

        assert_eq!(urls.len(), 2);
        assert!(urls.contains(&"https://example.com/css/main.css".to_string()));
        assert!(urls.contains(&"https://example.com/app/styles.css".to_string()));
    }

    #[test]
    fn test_url_filename() {
        assert_eq!(
            url_filename("https://example.com/js/bundle.js"),
            Some("bundle.js".to_string())
        );
        assert_eq!(
            url_filename("https://example.com/js/bundle.js?v=123"),
            Some("bundle.js".to_string())
        );
        assert_eq!(url_filename("https://example.com/"), None);
        assert_eq!(
            url_filename("https://example.com/path/"),
            Some("path".to_string())
        );
    }

    #[test]
    fn test_get_bundle_name() {
        // Parent directory name
        assert_eq!(
            get_bundle_name("https://example.com/navigation/index-C4LR0b0Z.js"),
            "navigation"
        );
        assert_eq!(
            get_bundle_name("https://example.com/assets/bundle.js"),
            "assets"
        );

        // Single file - strip hash and extension
        assert_eq!(
            get_bundle_name("https://example.com/bundle-abc123.js"),
            "bundle"
        );
        assert_eq!(
            get_bundle_name("https://example.com/app_1a2b3c4d.js"),
            "app"
        );

        // No hash to strip
        assert_eq!(get_bundle_name("https://example.com/main.js"), "main");

        // CSS files
        assert_eq!(
            get_bundle_name("https://example.com/styles/main-xyz789.css"),
            "styles"
        );

        // Fallback for edge cases
        assert_eq!(get_bundle_name("not-a-url"), "bundle");
    }
}
