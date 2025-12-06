#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! Browser automation for capturing JavaScript execution and network requests.
//!
//! This module provides functionality to:
//! - Launch a headless browser
//! - Navigate to URLs and wait for JavaScript execution
//! - Capture network requests (XHR, fetch, WebSocket)
//! - Extract dynamically loaded resources
//! - Intercept and record source map URLs
//!
//! The browser feature is optional and requires the `browser` feature flag.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use url::Url;

/// Progress events emitted during browser capture.
#[derive(Debug, Clone)]
pub enum CaptureProgress {
    /// Browser is launching.
    BrowserLaunching,
    /// Browser launched successfully.
    BrowserLaunched,
    /// Navigating to URL.
    Navigating {
        /// The URL being navigated to.
        url: String,
    },
    /// Network requests being captured (throttled updates).
    RequestsCaptured {
        /// Total requests captured.
        total: usize,
        /// Number of script requests.
        scripts: usize,
        /// Number of stylesheet requests.
        stylesheets: usize,
    },
    /// Waiting for page load event.
    WaitingForLoad {
        /// Seconds elapsed.
        elapsed_secs: u64,
        /// Total timeout in seconds.
        timeout_secs: u64,
    },
    /// Page load event fired.
    PageLoaded,
    /// Waiting extra time for dynamic content.
    ExtraWait {
        /// Seconds remaining.
        remaining_secs: u64,
    },
    /// Fetching response bodies for JS/CSS resources.
    FetchingBodies {
        /// Number of bodies fetched so far.
        completed: usize,
        /// Total number of bodies to fetch.
        total: usize,
    },
    /// Fetching external source map files.
    FetchingSourceMaps {
        /// Number of source maps fetched so far.
        completed: usize,
        /// Total number of source maps to fetch.
        total: usize,
    },
    /// Capture complete.
    Done,
}

/// Capture errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Browser launch failed.
    #[error("Failed to launch browser: {0}")]
    BrowserLaunch(String),

    /// Navigation failed.
    #[error("Navigation failed: {0}")]
    Navigation(String),

    /// Timeout waiting for page load.
    #[error("Timeout waiting for page: {0}")]
    Timeout(String),

    /// Invalid URL.
    #[error("Invalid URL: {0}")]
    InvalidUrl(#[from] url::ParseError),

    /// JavaScript execution error.
    #[error("JavaScript error: {0}")]
    JavaScript(String),

    /// Network error.
    #[error("Network error: {0}")]
    Network(String),

    /// Browser feature not enabled.
    #[error("Browser feature not enabled. Rebuild with --features browser")]
    BrowserNotEnabled,

    /// Chromiumoxide error.
    #[cfg(feature = "browser")]
    #[error("Browser error: {0}")]
    Chromium(#[from] chromiumoxide::error::CdpError),

    /// HTTP error (for fetching source maps).
    #[cfg(feature = "browser")]
    #[error("HTTP error: {0}")]
    Http(#[from] web2local_http::Error),

    /// Source map parsing error.
    #[cfg(feature = "browser")]
    #[error("Source map error: {0}")]
    SourceMap(#[from] web2local_sourcemap::Error),
}

/// A captured network request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapturedRequest {
    /// The request URL.
    pub url: String,
    /// HTTP method (GET, POST, etc.).
    pub method: String,
    /// Request type (XHR, Fetch, Script, Stylesheet, etc.).
    pub resource_type: ResourceType,
    /// Response status code, if available.
    pub status: Option<u16>,
    /// Response content type, if available.
    pub content_type: Option<String>,
    /// Response body size in bytes, if known.
    pub body_size: Option<u64>,
    /// Whether this request was from a service worker.
    pub from_service_worker: bool,
    /// Timestamp when the request was made.
    pub timestamp: f64,
    /// Response body content (populated for JS/CSS resources in browser mode).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Response body as bytes (for binary assets like images/fonts).
    #[serde(skip)]
    pub body_bytes: Option<Vec<u8>>,
    /// Response headers.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}

/// Type of network resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ResourceType {
    /// Main document.
    Document,
    /// JavaScript file.
    Script,
    /// CSS stylesheet.
    Stylesheet,
    /// Image file.
    Image,
    /// Font file.
    Font,
    /// `XMLHttpRequest`.
    Xhr,
    /// Fetch API request.
    Fetch,
    /// WebSocket connection.
    WebSocket,
    /// Media file (audio/video).
    Media,
    /// Web manifest.
    Manifest,
    /// Other resource type.
    Other,
}

impl ResourceType {
    /// Returns true if this is a JavaScript resource.
    #[must_use]
    pub const fn is_script(&self) -> bool {
        matches!(self, Self::Script)
    }

    /// Returns true if this is a dynamic request (XHR/Fetch).
    #[must_use]
    pub const fn is_dynamic(&self) -> bool {
        matches!(self, Self::Xhr | Self::Fetch)
    }
}

impl std::str::FromStr for ResourceType {
    type Err = std::convert::Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s.to_lowercase().as_str() {
            "document" => Self::Document,
            "script" => Self::Script,
            "stylesheet" => Self::Stylesheet,
            "image" => Self::Image,
            "font" => Self::Font,
            "xhr" => Self::Xhr,
            "fetch" => Self::Fetch,
            "websocket" => Self::WebSocket,
            "media" => Self::Media,
            "manifest" => Self::Manifest,
            _ => Self::Other,
        })
    }
}

/// Result of capturing a page.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CaptureResult {
    /// The final URL after redirects.
    pub final_url: String,
    /// Page title.
    pub title: Option<String>,
    /// All network requests captured.
    pub requests: Vec<CapturedRequest>,
    /// JavaScript files loaded.
    pub scripts: Vec<String>,
    /// CSS files loaded.
    pub stylesheets: Vec<String>,
    /// Source map URLs discovered.
    pub source_maps: Vec<String>,
    /// Errors encountered during capture.
    pub errors: Vec<String>,
    /// Console messages from the page.
    pub console_messages: Vec<ConsoleMessage>,
    /// Cookies set by the page.
    pub cookies: Vec<Cookie>,
    /// Local storage data.
    pub local_storage: BTreeMap<String, String>,
    /// Session storage data.
    pub session_storage: BTreeMap<String, String>,
    /// HTML document content (the main page).
    pub html_document: Option<String>,
    /// Fully populated bundles with source maps (browser mode only).
    #[cfg(feature = "browser")]
    #[serde(skip)]
    pub bundles: Vec<web2local_scraper::BundleInfo>,
    /// Captured static assets (browser mode only).
    #[cfg(feature = "browser")]
    #[serde(skip)]
    pub static_assets: Vec<web2local_asset::CapturedAsset>,
}

/// A console message from the page.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsoleMessage {
    /// Message level (log, warn, error, etc.).
    pub level: String,
    /// Message text.
    pub text: String,
    /// Timestamp.
    pub timestamp: f64,
}

/// A browser cookie.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cookie {
    /// Cookie name.
    pub name: String,
    /// Cookie value.
    pub value: String,
    /// Cookie domain.
    pub domain: String,
    /// Cookie path.
    pub path: String,
    /// Whether the cookie is secure.
    pub secure: bool,
    /// Whether the cookie is HTTP-only.
    pub http_only: bool,
}

/// Configuration for browser capture.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)]
pub struct CaptureConfig {
    /// Whether to run in headless mode.
    pub headless: bool,
    /// Viewport width.
    pub viewport_width: u32,
    /// Viewport height.
    pub viewport_height: u32,
    /// User agent string.
    pub user_agent: Option<String>,
    /// Timeout for page load.
    pub timeout: Duration,
    /// Whether to wait for network idle.
    pub wait_for_network_idle: bool,
    /// Additional time to wait after load.
    pub extra_wait: Duration,
    /// Whether to capture console messages.
    pub capture_console: bool,
    /// Whether to capture cookies.
    pub capture_cookies: bool,
    /// Whether to capture storage.
    pub capture_storage: bool,
    /// Whether to block images (faster loading).
    pub block_images: bool,
    /// Whether to block fonts (faster loading).
    pub block_fonts: bool,
    /// Custom JavaScript to inject before page load.
    pub inject_script: Option<String>,
    /// Whether to capture static assets (images, fonts, media, etc.).
    pub capture_static: bool,
    /// Whether to capture images.
    pub capture_images: bool,
    /// Whether to capture fonts.
    pub capture_fonts: bool,
    /// Whether to capture media (video/audio).
    pub capture_media: bool,
    /// Whether to capture external/cross-origin assets.
    pub capture_external: bool,
    /// Maximum asset size in bytes (default 50MB).
    pub max_asset_size: usize,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            headless: true,
            viewport_width: 1920,
            viewport_height: 1080,
            user_agent: None,
            timeout: Duration::from_secs(60),
            wait_for_network_idle: true,
            extra_wait: Duration::from_secs(2),
            capture_console: true,
            capture_cookies: false,
            capture_storage: false,
            block_images: false,
            block_fonts: false,
            inject_script: None,
            capture_static: true,
            capture_images: true,
            capture_fonts: true,
            capture_media: false, // Large files, opt-in
            capture_external: true,
            max_asset_size: 50 * 1024 * 1024, // 50MB
        }
    }
}

impl CaptureConfig {
    /// Creates a new config with default settings.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets headless mode.
    #[must_use]
    pub const fn headless(mut self, headless: bool) -> Self {
        self.headless = headless;
        self
    }

    /// Sets the timeout duration.
    #[must_use]
    pub const fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Sets whether to wait for network idle.
    #[must_use]
    pub const fn wait_for_network_idle(mut self, wait: bool) -> Self {
        self.wait_for_network_idle = wait;
        self
    }

    /// Sets extra wait time after load.
    #[must_use]
    pub const fn extra_wait(mut self, duration: Duration) -> Self {
        self.extra_wait = duration;
        self
    }

    /// Enables fast mode (blocks images and fonts).
    #[must_use]
    pub const fn fast_mode(mut self) -> Self {
        self.block_images = true;
        self.block_fonts = true;
        self
    }

    /// Sets a custom user agent.
    #[must_use]
    pub fn user_agent(mut self, ua: impl Into<String>) -> Self {
        self.user_agent = Some(ua.into());
        self
    }

    /// Sets JavaScript to inject before page load.
    #[must_use]
    pub fn inject_script(mut self, script: impl Into<String>) -> Self {
        self.inject_script = Some(script.into());
        self
    }
}

/// Extracts source map URLs from JavaScript content.
#[must_use]
pub fn extract_source_map_urls(js_content: &str) -> Vec<String> {
    let mut urls = Vec::new();

    // Look for //# sourceMappingURL=... or //@ sourceMappingURL=...
    for line in js_content.lines().rev().take(5) {
        let line = line.trim();
        if let Some(url) = line
            .strip_prefix("//# sourceMappingURL=")
            .or_else(|| line.strip_prefix("//@ sourceMappingURL="))
        {
            urls.push(url.to_string());
            break;
        }
        // Also check for CSS source maps
        if let Some(url) = line.strip_prefix("/*# sourceMappingURL=")
            && let Some(url) = url.strip_suffix("*/")
        {
            urls.push(url.trim().to_string());
            break;
        }
    }

    urls
}

/// Resolves a source map URL relative to the script URL.
#[must_use]
pub fn resolve_source_map_url(script_url: &str, source_map_url: &str) -> Option<String> {
    // If it's already absolute, return as-is
    if source_map_url.starts_with("http://")
        || source_map_url.starts_with("https://")
        || source_map_url.starts_with("//")
    {
        return Some(source_map_url.to_string());
    }

    // If it's a data URI, return as-is
    if source_map_url.starts_with("data:") {
        return Some(source_map_url.to_string());
    }

    // Resolve relative to script URL
    let base = Url::parse(script_url).ok()?;
    base.join(source_map_url).ok().map(|u| u.to_string())
}

/// Filters captured requests to find JavaScript files.
#[must_use]
pub fn filter_scripts(requests: &[CapturedRequest]) -> Vec<&CapturedRequest> {
    requests
        .iter()
        .filter(|r| {
            r.resource_type.is_script()
                || std::path::Path::new(&r.url)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("js"))
                || std::path::Path::new(&r.url)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("mjs"))
                || r.content_type
                    .as_ref()
                    .is_some_and(|ct| ct.contains("javascript"))
        })
        .collect()
}

/// Filters captured requests to find CSS files.
#[must_use]
pub fn filter_stylesheets(requests: &[CapturedRequest]) -> Vec<&CapturedRequest> {
    requests
        .iter()
        .filter(|r| {
            matches!(r.resource_type, ResourceType::Stylesheet)
                || std::path::Path::new(&r.url)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("css"))
                || r.content_type
                    .as_ref()
                    .is_some_and(|ct| ct.contains("text/css"))
        })
        .collect()
}

/// Filters captured requests to find dynamic API calls.
#[must_use]
pub fn filter_api_calls(requests: &[CapturedRequest]) -> Vec<&CapturedRequest> {
    requests
        .iter()
        .filter(|r| r.resource_type.is_dynamic())
        .collect()
}

/// Browser capture functionality (requires `browser` feature).
#[cfg(feature = "browser")]
#[allow(
    clippy::wildcard_imports,
    clippy::redundant_clone,
    clippy::implicit_clone,
    clippy::or_fun_call
)]
pub mod browser {
    use super::*;
    use chromiumoxide::browser::{Browser, BrowserConfig};
    use chromiumoxide::cdp::browser_protocol::network::{
        EventRequestWillBeSent, EventResponseReceived, GetResponseBodyParams, RequestId,
    };
    use chromiumoxide::cdp::browser_protocol::page::EventLoadEventFired;
    use chromiumoxide::handler::viewport::Viewport;
    use futures::StreamExt;
    use futures::lock::Mutex;
    use std::str::FromStr;
    use std::sync::Arc;
    use std::time::Instant;
    use switchy::unsync::sync::mpsc::Sender as MpscSender;
    use switchy::unsync::task::spawn;
    use switchy::unsync::time::{sleep, timeout};
    use web2local_asset::{AssetType, CapturedAsset, url_to_local_path};
    use web2local_http::HttpClient;
    use web2local_scraper::{BundleInfo, BundleKind};
    use web2local_sourcemap::{SourceMap, find_source_map_url, is_data_uri};

    /// Captures a page using a headless browser with progress reporting.
    ///
    /// This function:
    /// 1. Launches a headless browser and navigates to the URL
    /// 2. Captures all network requests and responses
    /// 3. Fetches response bodies for JS/CSS resources
    /// 4. Extracts source map URLs from response headers and content
    /// 5. Fetches and parses source maps (both external and inline)
    /// 6. Returns fully-populated `BundleInfo` entries with source maps
    ///
    /// # Errors
    ///
    /// Returns an error if browser launch or navigation fails.
    #[allow(clippy::too_many_lines)]
    pub async fn capture_page(
        url: &str,
        config: &CaptureConfig,
        http_client: &HttpClient,
        progress_tx: MpscSender<CaptureProgress>,
    ) -> Result<CaptureResult, Error> {
        let parsed_url = Url::parse(url)?;

        log::debug!("Starting browser capture for URL: {url}");

        // Emit: BrowserLaunching
        let _ = progress_tx.send(CaptureProgress::BrowserLaunching);

        // Build browser config
        log::debug!(
            "Building browser config: headless={}, viewport={}x{}",
            config.headless,
            config.viewport_width,
            config.viewport_height
        );
        let mut browser_config = BrowserConfig::builder();

        // Note: chromiumoxide is headless by default, with_head() makes it visible
        if !config.headless {
            browser_config = browser_config.with_head();
        }

        browser_config = browser_config.viewport(Viewport {
            width: config.viewport_width,
            height: config.viewport_height,
            device_scale_factor: None,
            emulating_mobile: false,
            is_landscape: true,
            has_touch: false,
        });

        // Note: chromiumoxide's BrowserConfigBuilder doesn't have user_agent method
        // User agent would need to be set via CDP after browser launch
        let _ = &config.user_agent; // Acknowledge the field exists but isn't used yet

        let browser_config = browser_config
            .build()
            .map_err(|e| Error::BrowserLaunch(e.to_string()))?;

        // Launch browser
        log::debug!("Launching browser...");
        let (browser, mut handler) = Browser::launch(browser_config)
            .await
            .map_err(|e| Error::BrowserLaunch(e.to_string()))?;
        log::debug!("Browser process started successfully");

        // Emit: BrowserLaunched
        let _ = progress_tx.send(CaptureProgress::BrowserLaunched);

        // Spawn handler task
        log::debug!("Spawning browser handler task...");
        let handler_task = spawn(async move {
            while let Some(event) = handler.next().await {
                if event.is_err() {
                    break;
                }
            }
        });
        log::debug!("Handler task spawned");

        // Create new page
        log::debug!("Creating new browser page...");
        let page = browser
            .new_page("about:blank")
            .await
            .map_err(|e| Error::Navigation(e.to_string()))?;
        log::debug!("Browser page created successfully");

        // Set up request interception
        let requests: Arc<Mutex<Vec<CapturedRequest>>> =
            Arc::new(Mutex::new(Vec::<CapturedRequest>::new()));
        let console_messages: Arc<Mutex<Vec<ConsoleMessage>>> =
            Arc::new(Mutex::new(Vec::<ConsoleMessage>::new()));
        let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::<String>::new()));
        // Track request IDs for JS/CSS resources (to fetch bodies later)
        let js_css_request_ids: Arc<Mutex<Vec<(RequestId, usize)>>> =
            Arc::new(Mutex::new(Vec::new()));

        // Throttle progress updates - track last update time
        let last_progress_update: Arc<Mutex<Instant>> = Arc::new(Mutex::new(Instant::now()));
        let progress_tx_clone = progress_tx.clone();

        // Subscribe to network events
        log::debug!("Subscribing to EventRequestWillBeSent...");
        let requests_clone: Arc<Mutex<Vec<CapturedRequest>>> = Arc::clone(&requests);
        let last_progress_clone = Arc::clone(&last_progress_update);
        let mut request_stream = page
            .event_listener::<EventRequestWillBeSent>()
            .await
            .map_err(|e| Error::Network(e.to_string()))?;
        log::debug!("EventRequestWillBeSent subscription successful");

        let request_task = spawn(async move {
            while let Some(event) = request_stream.next().await {
                let mut reqs = requests_clone.lock().await;
                reqs.push(CapturedRequest {
                    url: event.request.url.clone(),
                    method: event.request.method.clone(),
                    resource_type: ResourceType::from_str(
                        &event
                            .r#type
                            .as_ref()
                            .map_or("other".to_string(), |t| format!("{t:?}")),
                    )
                    .unwrap_or(ResourceType::Other),
                    status: None,
                    content_type: None,
                    body_size: None,
                    from_service_worker: false,
                    timestamp: *event.timestamp.inner(),
                    body: None,
                    body_bytes: None,
                    headers: BTreeMap::new(),
                });

                // Throttle progress updates to every 500ms
                let mut last_update = last_progress_clone.lock().await;
                if last_update.elapsed() >= Duration::from_millis(500) {
                    let total = reqs.len();
                    let scripts = reqs.iter().filter(|r| r.resource_type.is_script()).count();
                    let stylesheets = reqs
                        .iter()
                        .filter(|r| matches!(r.resource_type, ResourceType::Stylesheet))
                        .count();
                    let _ = progress_tx_clone.send(CaptureProgress::RequestsCaptured {
                        total,
                        scripts,
                        stylesheets,
                    });
                    *last_update = Instant::now();
                }
            }
        });

        // Subscribe to response events
        log::debug!("Subscribing to EventResponseReceived...");
        let requests_clone: Arc<Mutex<Vec<CapturedRequest>>> = Arc::clone(&requests);
        let js_css_request_ids_clone = Arc::clone(&js_css_request_ids);
        let mut response_stream = page
            .event_listener::<EventResponseReceived>()
            .await
            .map_err(|e| Error::Network(e.to_string()))?;
        log::debug!("EventResponseReceived subscription successful");

        let response_task = spawn(async move {
            while let Some(event) = response_stream.next().await {
                let mut reqs = requests_clone.lock().await;
                // Find and update the matching request
                for (idx, req) in reqs.iter_mut().enumerate().rev() {
                    if req.url == event.response.url {
                        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                        let status = event.response.status as u16;
                        req.status = Some(status);
                        req.content_type = Some(event.response.mime_type.clone());

                        // Store response headers
                        if let Some(headers_map) = event.response.headers.inner().as_object() {
                            for (key, value) in headers_map {
                                if let Some(v) = value.as_str() {
                                    req.headers.insert(key.to_lowercase(), v.to_string());
                                }
                            }
                        }

                        // Track JS/CSS request IDs for body fetching
                        if matches!(
                            req.resource_type,
                            ResourceType::Script | ResourceType::Stylesheet
                        ) {
                            let mut ids = js_css_request_ids_clone.lock().await;
                            ids.push((event.request_id.clone(), idx));
                        }
                        break;
                    }
                }
            }
        });

        // Inject script if configured
        if let Some(ref script) = config.inject_script {
            page.evaluate(script.clone())
                .await
                .map_err(|e| Error::JavaScript(e.to_string()))?;
        }

        // Subscribe to load event BEFORE navigating (to avoid race condition)
        log::debug!("Subscribing to EventLoadEventFired...");
        let mut load_stream = page
            .event_listener::<EventLoadEventFired>()
            .await
            .map_err(|e| Error::Navigation(e.to_string()))?;
        log::debug!("EventLoadEventFired subscription successful");

        // Emit: Navigating
        let _ = progress_tx.send(CaptureProgress::Navigating {
            url: url.to_string(),
        });

        // Navigate to URL (returns quickly, doesn't wait for full load)
        log::debug!("Navigating to URL: {}", parsed_url.as_str());
        page.goto(parsed_url.as_str())
            .await
            .map_err(|e| Error::Navigation(e.to_string()))?;
        log::debug!("Navigation initiated successfully");

        let timeout_secs = config.timeout.as_secs();
        let start = Instant::now();

        loop {
            // Wait 1 second or for load event
            match timeout(Duration::from_secs(1), load_stream.next()).await {
                Ok(Some(_)) => {
                    // Load event fired
                    let _ = progress_tx.send(CaptureProgress::PageLoaded);
                    break;
                }
                Ok(None) => {
                    return Err(Error::Timeout("Load event stream ended".to_string()));
                }
                Err(_) => {
                    // 1 second timeout elapsed, check total time
                    let elapsed = start.elapsed();
                    if elapsed >= config.timeout {
                        return Err(Error::Timeout(format!(
                            "Page load timeout after {:?}",
                            config.timeout
                        )));
                    }
                    // Emit progress update
                    let _ = progress_tx.send(CaptureProgress::WaitingForLoad {
                        elapsed_secs: elapsed.as_secs(),
                        timeout_secs,
                    });
                }
            }
        }

        // Extra wait for dynamic content with progress
        if !config.extra_wait.is_zero() {
            let total_wait = config.extra_wait.as_secs();
            for remaining in (1..=total_wait).rev() {
                let _ = progress_tx.send(CaptureProgress::ExtraWait {
                    remaining_secs: remaining,
                });
                sleep(Duration::from_secs(1)).await;
            }
        }

        // Get final URL and title
        log::debug!("Getting final URL and page title...");
        let final_url = page
            .url()
            .await
            .map_err(|e| Error::Navigation(e.to_string()))?
            .unwrap_or_else(|| url.to_string());

        let title = page
            .get_title()
            .await
            .map_err(|e| Error::JavaScript(e.to_string()))?;
        log::debug!("Final URL: {final_url}, Title: {title:?}");

        // Capture the HTML document content
        let html_document = match page.content().await {
            Ok(html) => {
                log::debug!("Captured HTML document: {} bytes", html.len());
                Some(html)
            }
            Err(e) => {
                log::warn!("Failed to capture HTML document: {e}");
                None
            }
        };

        // Collect storage if configured
        let mut local_storage = BTreeMap::new();
        let mut session_storage = BTreeMap::new();

        if config.capture_storage {
            // Get localStorage
            if let Ok(result) = page.evaluate("JSON.stringify(localStorage)").await
                && let Ok(json) = result.into_value::<String>()
                && let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(&json)
            {
                local_storage = map;
            }

            // Get sessionStorage
            if let Ok(result) = page.evaluate("JSON.stringify(sessionStorage)").await
                && let Ok(json) = result.into_value::<String>()
                && let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(&json)
            {
                session_storage = map;
            }
        }

        // Collect cookies if configured
        let cookies = if config.capture_cookies
            && let Ok(browser_cookies) = page.get_cookies().await
        {
            browser_cookies
                .into_iter()
                .map(|c| Cookie {
                    name: c.name,
                    value: c.value,
                    domain: c.domain,
                    path: c.path,
                    secure: c.secure,
                    http_only: c.http_only,
                })
                .collect()
        } else {
            Vec::new()
        };

        // Abort event tasks
        log::debug!("Aborting event listener tasks...");
        request_task.abort();
        response_task.abort();

        // Collect results - lock and clone the data
        log::debug!("Collecting captured data...");
        let mut requests = requests.lock().await.clone();
        let console_messages = console_messages.lock().await.clone();
        let errors = errors.lock().await.clone();
        let js_css_ids = js_css_request_ids.lock().await.clone();

        // Fetch response bodies for JS/CSS resources
        let total_bodies = js_css_ids.len();
        log::debug!("Fetching response bodies for {total_bodies} JS/CSS resources...");
        for (i, (request_id, req_idx)) in js_css_ids.iter().enumerate() {
            let _ = progress_tx.send(CaptureProgress::FetchingBodies {
                completed: i,
                total: total_bodies,
            });

            match page
                .execute(GetResponseBodyParams::new(request_id.clone()))
                .await
            {
                Ok(response) => {
                    let body = if response.base64_encoded {
                        // Decode base64
                        use base64::Engine;
                        match base64::engine::general_purpose::STANDARD
                            .decode(response.body.as_bytes())
                        {
                            Ok(bytes) => String::from_utf8(bytes).ok(),
                            Err(e) => {
                                log::warn!(
                                    "Failed to decode base64 body for {}: {e}",
                                    requests[*req_idx].url
                                );
                                None
                            }
                        }
                    } else {
                        Some(response.body.clone())
                    };
                    requests[*req_idx].body = body;
                }
                Err(e) => {
                    log::debug!(
                        "Failed to get response body for {}: {e}",
                        requests[*req_idx].url
                    );
                }
            }
        }

        // Final progress update for bodies
        let _ = progress_tx.send(CaptureProgress::FetchingBodies {
            completed: total_bodies,
            total: total_bodies,
        });

        // Now close the browser
        log::debug!("Closing browser...");
        handler_task.abort();

        // Extract scripts and stylesheets
        let scripts: Vec<String> = filter_scripts(&requests)
            .iter()
            .map(|r| r.url.clone())
            .collect();

        let stylesheets: Vec<String> = filter_stylesheets(&requests)
            .iter()
            .map(|r| r.url.clone())
            .collect();

        // Build bundle data: extract source map URLs from headers and content
        // Also capture the bundle content for saving bundles without source maps
        let mut bundle_data: Vec<(String, BundleKind, Option<String>, Option<String>)> = Vec::new();

        for req in &requests {
            if !matches!(
                req.resource_type,
                ResourceType::Script | ResourceType::Stylesheet
            ) {
                continue;
            }

            let kind = if req.resource_type == ResourceType::Script {
                BundleKind::JavaScript
            } else {
                BundleKind::Css
            };

            // Check SourceMap header first (case-insensitive)
            let source_map_url = req
                .headers
                .get("sourcemap")
                .or_else(|| req.headers.get("x-sourcemap"))
                .cloned()
                .or_else(|| {
                    // Parse from body content
                    req.body.as_ref().and_then(|body| find_source_map_url(body))
                });

            // Resolve relative URL
            let resolved_url = source_map_url.and_then(|sm_url| {
                if is_data_uri(&sm_url) || sm_url.starts_with("http") {
                    Some(sm_url)
                } else {
                    resolve_source_map_url(&req.url, &sm_url)
                }
            });

            // Include the bundle content for saving
            bundle_data.push((req.url.clone(), kind, resolved_url, req.body.clone()));
        }

        // Fetch and parse source maps
        let mut bundles: Vec<BundleInfo> = Vec::new();
        let mut source_map_urls: Vec<String> = Vec::new();
        let total_maps = bundle_data.len();
        log::debug!("Processing {total_maps} bundles for source maps...");

        for (i, (bundle_url, kind, source_map_url, bundle_content)) in
            bundle_data.into_iter().enumerate()
        {
            let _ = progress_tx.send(CaptureProgress::FetchingSourceMaps {
                completed: i,
                total: total_maps,
            });

            let (resolved_url, source_map) = match source_map_url {
                Some(ref sm_url) if is_data_uri(sm_url) => {
                    // Inline data URI - parse directly
                    match SourceMap::from_data_uri(sm_url) {
                        Ok(sm) => {
                            source_map_urls.push(sm_url.clone());
                            (Some(sm_url.clone()), Some(sm))
                        }
                        Err(e) => {
                            log::warn!("Failed to parse inline source map for {bundle_url}: {e}");
                            (Some(sm_url.clone()), None)
                        }
                    }
                }
                Some(ref sm_url) => {
                    // External source map - fetch it
                    source_map_urls.push(sm_url.clone());
                    match http_client.fetch_text(sm_url).await {
                        Ok(content) => match SourceMap::parse(&content) {
                            Ok(sm) => (Some(sm_url.clone()), Some(sm)),
                            Err(e) => {
                                log::warn!("Failed to parse source map {sm_url}: {e}");
                                (Some(sm_url.clone()), None)
                            }
                        },
                        Err(e) => {
                            log::warn!("Failed to fetch source map {sm_url}: {e}");
                            (Some(sm_url.clone()), None)
                        }
                    }
                }
                None => (None, None),
            };

            bundles.push(BundleInfo {
                url: bundle_url,
                kind,
                source_map_url: resolved_url,
                source_map,
                bundle_content,
            });
        }

        // Final progress update for source maps
        let _ = progress_tx.send(CaptureProgress::FetchingSourceMaps {
            completed: total_maps,
            total: total_maps,
        });

        // Capture static assets if enabled
        let static_assets = if config.capture_static {
            capture_static_assets(&requests, &final_url, config, http_client).await
        } else {
            Vec::new()
        };

        // Emit: Done
        let _ = progress_tx.send(CaptureProgress::Done);

        log::debug!(
            "Capture complete: {} requests, {} scripts, {} stylesheets, {} bundles",
            requests.len(),
            scripts.len(),
            stylesheets.len(),
            bundles.len()
        );

        Ok(CaptureResult {
            final_url,
            title,
            requests,
            scripts,
            stylesheets,
            source_maps: source_map_urls,
            errors,
            console_messages,
            cookies,
            local_storage,
            session_storage,
            html_document,
            bundles,
            static_assets,
        })
    }

    /// Captures static assets (images, fonts, media) from the network requests.
    ///
    /// This function processes captured requests and downloads binary content
    /// for assets that match the capture configuration.
    async fn capture_static_assets(
        requests: &[CapturedRequest],
        base_url: &str,
        config: &CaptureConfig,
        http_client: &HttpClient,
    ) -> Vec<CapturedAsset> {
        let mut assets = Vec::new();
        let mut seen_urls = std::collections::BTreeSet::new();

        for req in requests {
            // Skip if we've already processed this URL
            if seen_urls.contains(&req.url) {
                continue;
            }

            // Determine asset type from resource type or content type
            let asset_type = match req.resource_type {
                ResourceType::Image => AssetType::Image,
                ResourceType::Font => AssetType::Font,
                ResourceType::Media => AssetType::Media,
                ResourceType::Stylesheet => AssetType::Css,
                _ => {
                    // Check content type if available
                    req.content_type
                        .as_ref()
                        .map_or(AssetType::Other, |ct| AssetType::from_content_type(ct))
                }
            };

            // Check if we should capture this asset type
            // Note: CSS/JS are handled separately via bundles
            let should_capture = match asset_type {
                AssetType::Image => config.capture_images,
                AssetType::Font => config.capture_fonts,
                AssetType::Media => config.capture_media,
                AssetType::Css | AssetType::JavaScript | AssetType::Html | AssetType::Other => {
                    false
                }
            };

            if !should_capture {
                continue;
            }

            // Check if it's external and if we're capturing external assets
            if !config.capture_external
                && let (Ok(req_url), Ok(base)) = (Url::parse(&req.url), Url::parse(base_url))
                && req_url.origin() != base.origin()
            {
                continue;
            }

            // Check file size limit
            #[allow(clippy::cast_possible_truncation)]
            if let Some(size) = req.body_size
                && (size as usize) > config.max_asset_size
            {
                log::debug!("Skipping {} - exceeds max size: {size} bytes", req.url);
                continue;
            }

            // Generate local path
            let local_path = match url_to_local_path(&req.url, base_url) {
                Ok(path) => path,
                Err(e) => {
                    log::debug!("Failed to generate local path for {}: {e}", req.url);
                    continue;
                }
            };

            // Use body_bytes if already captured, otherwise fetch the asset
            let content = if let Some(ref bytes) = req.body_bytes {
                Some(bytes.clone())
            } else {
                // Fetch the asset content
                match http_client.fetch_bytes(&req.url).await {
                    Ok(bytes) => {
                        if bytes.len() > config.max_asset_size {
                            log::debug!(
                                "Skipping {} - fetched size exceeds max: {} bytes",
                                req.url,
                                bytes.len()
                            );
                            continue;
                        }
                        Some(bytes)
                    }
                    Err(e) => {
                        log::debug!("Failed to fetch {}: {e}", req.url);
                        continue;
                    }
                }
            };

            if let Some(bytes) = content {
                let content_type = req
                    .content_type
                    .clone()
                    .unwrap_or_else(|| "application/octet-stream".to_string());

                seen_urls.insert(req.url.clone());
                assets.push(CapturedAsset::new_binary(
                    req.url.clone(),
                    local_path,
                    content_type,
                    bytes,
                    false,
                ));
            }
        }

        log::debug!("Captured {} static assets", assets.len());
        assets
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resource_type_from_str() {
        assert_eq!(
            "script".parse::<ResourceType>().unwrap(),
            ResourceType::Script
        );
        assert_eq!(
            "Script".parse::<ResourceType>().unwrap(),
            ResourceType::Script
        );
        assert_eq!(
            "SCRIPT".parse::<ResourceType>().unwrap(),
            ResourceType::Script
        );
        assert_eq!("xhr".parse::<ResourceType>().unwrap(), ResourceType::Xhr);
        assert_eq!(
            "fetch".parse::<ResourceType>().unwrap(),
            ResourceType::Fetch
        );
        assert_eq!(
            "unknown".parse::<ResourceType>().unwrap(),
            ResourceType::Other
        );
    }

    #[test]
    fn test_resource_type_methods() {
        assert!(ResourceType::Script.is_script());
        assert!(!ResourceType::Stylesheet.is_script());
        assert!(ResourceType::Xhr.is_dynamic());
        assert!(ResourceType::Fetch.is_dynamic());
        assert!(!ResourceType::Script.is_dynamic());
    }

    #[test]
    fn test_extract_source_map_urls() {
        let js = r"
            function foo() {}
            //# sourceMappingURL=app.js.map
        ";
        let urls = extract_source_map_urls(js);
        assert_eq!(urls, vec!["app.js.map"]);

        let js_at = r"
            function bar() {}
            //@ sourceMappingURL=legacy.js.map
        ";
        let urls = extract_source_map_urls(js_at);
        assert_eq!(urls, vec!["legacy.js.map"]);

        let css = r"
            .foo { color: red; }
            /*# sourceMappingURL=styles.css.map */
        ";
        let urls = extract_source_map_urls(css);
        assert_eq!(urls, vec!["styles.css.map"]);
    }

    #[test]
    fn test_resolve_source_map_url() {
        // Absolute URL
        assert_eq!(
            resolve_source_map_url(
                "https://example.com/js/app.js",
                "https://cdn.example.com/maps/app.js.map"
            ),
            Some("https://cdn.example.com/maps/app.js.map".to_string())
        );

        // Relative URL
        assert_eq!(
            resolve_source_map_url("https://example.com/js/app.js", "app.js.map"),
            Some("https://example.com/js/app.js.map".to_string())
        );

        // Parent relative URL
        assert_eq!(
            resolve_source_map_url("https://example.com/js/app.js", "../maps/app.js.map"),
            Some("https://example.com/maps/app.js.map".to_string())
        );

        // Data URI
        assert_eq!(
            resolve_source_map_url(
                "https://example.com/js/app.js",
                "data:application/json;base64,..."
            ),
            Some("data:application/json;base64,...".to_string())
        );
    }

    #[test]
    fn test_filter_scripts() {
        let requests = vec![
            CapturedRequest {
                url: "https://example.com/app.js".to_string(),
                method: "GET".to_string(),
                resource_type: ResourceType::Script,
                status: Some(200),
                content_type: Some("application/javascript".to_string()),
                body_size: None,
                from_service_worker: false,
                timestamp: 0.0,
                body: None,
                body_bytes: None,
                headers: BTreeMap::new(),
            },
            CapturedRequest {
                url: "https://example.com/styles.css".to_string(),
                method: "GET".to_string(),
                resource_type: ResourceType::Stylesheet,
                status: Some(200),
                content_type: Some("text/css".to_string()),
                body_size: None,
                from_service_worker: false,
                timestamp: 0.0,
                body: None,
                body_bytes: None,
                headers: BTreeMap::new(),
            },
        ];

        let scripts = filter_scripts(&requests);
        assert_eq!(scripts.len(), 1);
        assert_eq!(scripts[0].url, "https://example.com/app.js");
    }

    #[test]
    fn test_filter_api_calls() {
        let requests = vec![
            CapturedRequest {
                url: "https://api.example.com/data".to_string(),
                method: "GET".to_string(),
                resource_type: ResourceType::Fetch,
                status: Some(200),
                content_type: Some("application/json".to_string()),
                body_size: None,
                from_service_worker: false,
                timestamp: 0.0,
                body: None,
                body_bytes: None,
                headers: BTreeMap::new(),
            },
            CapturedRequest {
                url: "https://example.com/app.js".to_string(),
                method: "GET".to_string(),
                resource_type: ResourceType::Script,
                status: Some(200),
                content_type: None,
                body_size: None,
                from_service_worker: false,
                timestamp: 0.0,
                body: None,
                body_bytes: None,
                headers: BTreeMap::new(),
            },
        ];

        let api_calls = filter_api_calls(&requests);
        assert_eq!(api_calls.len(), 1);
        assert_eq!(api_calls[0].url, "https://api.example.com/data");
    }

    #[test]
    fn test_capture_config_builder() {
        let config = CaptureConfig::new()
            .headless(true)
            .timeout(Duration::from_secs(60))
            .fast_mode()
            .user_agent("TestBot/1.0");

        assert!(config.headless);
        assert_eq!(config.timeout, Duration::from_secs(60));
        assert!(config.block_images);
        assert!(config.block_fonts);
        assert_eq!(config.user_agent, Some("TestBot/1.0".to_string()));
    }

    #[test]
    fn test_capture_result_serialization() {
        let result = CaptureResult {
            final_url: "https://example.com".to_string(),
            title: Some("Example".to_string()),
            requests: vec![],
            scripts: vec!["app.js".to_string()],
            stylesheets: vec!["styles.css".to_string()],
            source_maps: vec![],
            errors: vec![],
            console_messages: vec![],
            cookies: vec![],
            local_storage: BTreeMap::new(),
            session_storage: BTreeMap::new(),
            html_document: None,
            #[cfg(feature = "browser")]
            bundles: vec![],
            #[cfg(feature = "browser")]
            static_assets: vec![],
        };

        let json = serde_json::to_string(&result).unwrap();
        assert!(json.contains("example.com"));
        assert!(json.contains("app.js"));

        let deserialized: CaptureResult = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.final_url, result.final_url);
    }
}
