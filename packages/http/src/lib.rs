#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! HTTP client with browser-like headers and caching for web2local.
//!
//! Provides an HTTP client that mimics browser requests and supports
//! response caching for improved performance.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use switchy::http::Client;
use url::Url;
use web2local_cache::{Cache, CacheConfig, CachedResponse};

/// HTTP client errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// HTTP request failed.
    #[error("HTTP request failed: {0}")]
    Request(#[from] switchy::http::Error),

    /// Invalid URL.
    #[error("Invalid URL: {0}")]
    InvalidUrl(#[from] url::ParseError),

    /// Cache error.
    #[error("Cache error: {0}")]
    Cache(#[from] web2local_cache::Error),

    /// Non-successful HTTP status code.
    #[error("HTTP error {status}: {url}")]
    HttpStatus {
        /// The HTTP status code.
        status: u16,
        /// The URL that returned the error.
        url: String,
    },

    /// JSON parsing error.
    #[error("JSON parsing error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Default user agent string.
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

/// Static HTTP client instance.
static CLIENT: LazyLock<Client> = LazyLock::new(|| {
    Client::builder()
        .build()
        .expect("failed to create HTTP client")
});

/// Configuration for the HTTP client.
#[derive(Debug, Clone)]
pub struct HttpClientConfig {
    /// Directory for response caching.
    pub cache_dir: Option<PathBuf>,
    /// Default cache TTL.
    pub cache_ttl: Duration,
    /// Maximum concurrent requests.
    pub max_concurrent: usize,
    /// Request timeout.
    pub timeout: Duration,
}

impl Default for HttpClientConfig {
    fn default() -> Self {
        Self {
            cache_dir: None,
            cache_ttl: Duration::from_secs(3600), // 1 hour
            max_concurrent: 10,
            timeout: Duration::from_secs(30),
        }
    }
}

/// Internal state for the HTTP client.
struct HttpClientInner {
    cache: Option<Cache<CachedResponse>>,
    config: HttpClientConfig,
}

/// An HTTP client with browser-like headers and optional caching.
///
/// This client is cheaply cloneable via internal `Arc`.
#[derive(Clone)]
pub struct HttpClient {
    inner: Arc<HttpClientInner>,
}

impl HttpClient {
    /// Creates a new HTTP client with the given configuration.
    ///
    /// # Panics
    ///
    /// This function will never panic under normal conditions.
    #[must_use]
    pub fn new(config: HttpClientConfig) -> Self {
        let cache = config.cache_dir.as_ref().map(|dir| {
            Cache::new(CacheConfig {
                memory_capacity: std::num::NonZeroUsize::new(500).expect("500 is non-zero"),
                disk_cache_dir: Some(dir.clone()),
                default_ttl: config.cache_ttl,
            })
        });

        Self {
            inner: Arc::new(HttpClientInner { cache, config }),
        }
    }

    /// Creates a new HTTP client with default configuration.
    #[must_use]
    pub fn with_defaults() -> Self {
        Self::new(HttpClientConfig::default())
    }

    /// Creates a new HTTP client with caching enabled.
    #[must_use]
    pub fn with_cache(cache_dir: PathBuf) -> Self {
        Self::new(HttpClientConfig {
            cache_dir: Some(cache_dir),
            ..Default::default()
        })
    }

    /// Fetches a URL and returns the response body as text.
    ///
    /// # Errors
    ///
    /// * If the HTTP request fails
    /// * If the response status is not successful (2xx)
    /// * If caching operations fail
    pub async fn fetch_text(&self, url: &str) -> Result<String, Error> {
        let response = self.fetch(url).await?;
        Ok(response.body)
    }

    /// Fetches a URL and returns the response body as bytes.
    ///
    /// This method bypasses the cache and fetches directly since binary data
    /// is not cached by this client.
    ///
    /// # Errors
    ///
    /// * If the HTTP request fails
    /// * If the response status is not successful (2xx)
    pub async fn fetch_bytes(&self, url: &str) -> Result<Vec<u8>, Error> {
        let response = self.make_binary_request(url).await?;
        Ok(response)
    }

    /// Fetches a URL and returns the full cached response.
    ///
    /// # Errors
    ///
    /// * If the HTTP request fails
    /// * If the response status is not successful (2xx)
    /// * If caching operations fail
    pub async fn fetch(&self, url: &str) -> Result<CachedResponse, Error> {
        // Try cache first
        if let Some(ref cache) = self.inner.cache {
            let cache_key = Cache::<CachedResponse>::key(url);
            if let Ok(cached) = cache.get(&cache_key) {
                return Ok(cached);
            }
        }

        // Make the request
        let response = self.make_request(url).await?;

        // Cache the response
        if let Some(ref cache) = self.inner.cache {
            let cache_key = Cache::<CachedResponse>::key(url);
            let _ = cache.set_with_ttl(&cache_key, response.clone(), self.inner.config.cache_ttl);
        }

        Ok(response)
    }

    /// Makes an HTTP request with browser-like headers.
    async fn make_request(&self, url: &str) -> Result<CachedResponse, Error> {
        let parsed_url = Url::parse(url)?;
        let referer = format!(
            "{}://{}",
            parsed_url.scheme(),
            parsed_url.host_str().unwrap_or("")
        );

        let mut response = CLIENT
            .get(url)
            .header("User-Agent", USER_AGENT)
            .header("Accept", "*/*")
            .header("Accept-Language", "en-US,en;q=0.9")
            .header("Referer", &referer)
            .send()
            .await?;

        let status = response.status().as_u16();

        if !is_success_status(status) {
            return Err(Error::HttpStatus {
                status,
                url: url.to_string(),
            });
        }

        // Extract headers - switchy returns BTreeMap<String, String>
        let headers: BTreeMap<String, String> = response
            .headers()
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();

        let body = response.text().await?;

        Ok(CachedResponse {
            body,
            headers,
            status,
        })
    }

    /// Makes an HTTP request for binary content with browser-like headers.
    async fn make_binary_request(&self, url: &str) -> Result<Vec<u8>, Error> {
        let parsed_url = Url::parse(url)?;
        let referer = format!(
            "{}://{}",
            parsed_url.scheme(),
            parsed_url.host_str().unwrap_or("")
        );

        let response = CLIENT
            .get(url)
            .header("User-Agent", USER_AGENT)
            .header("Accept", "*/*")
            .header("Accept-Language", "en-US,en;q=0.9")
            .header("Referer", &referer)
            .send()
            .await?;

        let status = response.status().as_u16();

        if !is_success_status(status) {
            return Err(Error::HttpStatus {
                status,
                url: url.to_string(),
            });
        }

        let bytes = response.bytes().await?;

        Ok(bytes.to_vec())
    }

    /// Fetches a URL and parses the response as JSON.
    ///
    /// # Errors
    ///
    /// * If the HTTP request fails
    /// * If JSON parsing fails
    pub async fn fetch_json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T, Error> {
        let response = self.fetch(url).await?;
        let parsed: T = serde_json::from_str(&response.body)?;
        Ok(parsed)
    }

    /// Resolves a potentially relative URL against a base URL.
    ///
    /// # Errors
    ///
    /// * If URL parsing fails
    pub fn resolve_url(base: &str, relative: &str) -> Result<String, Error> {
        let base_url = Url::parse(base)?;
        let resolved = base_url.join(relative)?;
        Ok(resolved.to_string())
    }
}

/// Returns whether a status code indicates success (2xx).
#[must_use]
fn is_success_status(status: u16) -> bool {
    (200..300).contains(&status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_url_absolute() {
        let result =
            HttpClient::resolve_url("https://example.com/page", "https://other.com/file.js");
        assert_eq!(result.unwrap(), "https://other.com/file.js");
    }

    #[test]
    fn test_resolve_url_relative() {
        let result = HttpClient::resolve_url("https://example.com/page/", "file.js");
        assert_eq!(result.unwrap(), "https://example.com/page/file.js");
    }

    #[test]
    fn test_resolve_url_root_relative() {
        let result = HttpClient::resolve_url("https://example.com/page/", "/assets/file.js");
        assert_eq!(result.unwrap(), "https://example.com/assets/file.js");
    }

    #[test]
    fn test_resolve_url_parent() {
        let result = HttpClient::resolve_url("https://example.com/page/sub/", "../file.js");
        assert_eq!(result.unwrap(), "https://example.com/page/file.js");
    }

    #[test]
    fn test_is_success_status() {
        assert!(is_success_status(200));
        assert!(is_success_status(201));
        assert!(is_success_status(299));
        assert!(!is_success_status(199));
        assert!(!is_success_status(300));
        assert!(!is_success_status(404));
        assert!(!is_success_status(500));
    }
}
