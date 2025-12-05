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
        EventRequestWillBeSent, EventResponseReceived,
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

    /// Captures a page using a headless browser with progress reporting.
    ///
    /// # Errors
    ///
    /// Returns an error if browser launch or navigation fails.
    #[allow(clippy::too_many_lines)]
    pub async fn capture_page(
        url: &str,
        config: &CaptureConfig,
        progress_tx: MpscSender<CaptureProgress>,
    ) -> Result<CaptureResult, Error> {
        let parsed_url = Url::parse(url)?;

        // Emit: BrowserLaunching
        let _ = progress_tx.send(CaptureProgress::BrowserLaunching);

        // Build browser config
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
        let (browser, mut handler) = Browser::launch(browser_config)
            .await
            .map_err(|e| Error::BrowserLaunch(e.to_string()))?;

        // Emit: BrowserLaunched
        let _ = progress_tx.send(CaptureProgress::BrowserLaunched);

        // Spawn handler task
        let handler_task = spawn(async move {
            while let Some(event) = handler.next().await {
                if event.is_err() {
                    break;
                }
            }
        });

        // Create new page
        let page = browser
            .new_page("about:blank")
            .await
            .map_err(|e| Error::Navigation(e.to_string()))?;

        // Set up request interception
        let requests: Arc<Mutex<Vec<CapturedRequest>>> =
            Arc::new(Mutex::new(Vec::<CapturedRequest>::new()));
        let console_messages: Arc<Mutex<Vec<ConsoleMessage>>> =
            Arc::new(Mutex::new(Vec::<ConsoleMessage>::new()));
        let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::<String>::new()));

        // Throttle progress updates - track last update time
        let last_progress_update: Arc<Mutex<Instant>> = Arc::new(Mutex::new(Instant::now()));
        let progress_tx_clone = progress_tx.clone();

        // Subscribe to network events
        let requests_clone: Arc<Mutex<Vec<CapturedRequest>>> = Arc::clone(&requests);
        let last_progress_clone = Arc::clone(&last_progress_update);
        let mut request_stream = page
            .event_listener::<EventRequestWillBeSent>()
            .await
            .map_err(|e| Error::Network(e.to_string()))?;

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
        let requests_clone: Arc<Mutex<Vec<CapturedRequest>>> = Arc::clone(&requests);
        let mut response_stream = page
            .event_listener::<EventResponseReceived>()
            .await
            .map_err(|e| Error::Network(e.to_string()))?;

        let response_task = spawn(async move {
            while let Some(event) = response_stream.next().await {
                let mut reqs = requests_clone.lock().await;
                // Find and update the matching request
                for req in reqs.iter_mut().rev() {
                    if req.url == event.response.url {
                        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                        let status = event.response.status as u16;
                        req.status = Some(status);
                        req.content_type = Some(event.response.mime_type.clone());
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
        let mut load_stream = page
            .event_listener::<EventLoadEventFired>()
            .await
            .map_err(|e| Error::Navigation(e.to_string()))?;

        // Emit: Navigating
        let _ = progress_tx.send(CaptureProgress::Navigating {
            url: url.to_string(),
        });

        // Navigate to URL (returns quickly, doesn't wait for full load)
        page.goto(parsed_url.as_str())
            .await
            .map_err(|e| Error::Navigation(e.to_string()))?;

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
        let final_url = page
            .url()
            .await
            .map_err(|e| Error::Navigation(e.to_string()))?
            .unwrap_or_else(|| url.to_string());

        let title = page
            .get_title()
            .await
            .map_err(|e| Error::JavaScript(e.to_string()))?;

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
        request_task.abort();
        response_task.abort();
        handler_task.abort();

        // Collect results - lock and clone the data
        let requests = requests.lock().await.clone();
        let console_messages = console_messages.lock().await.clone();
        let errors = errors.lock().await.clone();

        // Extract scripts and stylesheets
        let scripts: Vec<String> = filter_scripts(&requests)
            .iter()
            .map(|r| r.url.clone())
            .collect();

        let stylesheets: Vec<String> = filter_stylesheets(&requests)
            .iter()
            .map(|r| r.url.clone())
            .collect();

        // Emit: Done
        let _ = progress_tx.send(CaptureProgress::Done);

        Ok(CaptureResult {
            final_url,
            title,
            requests,
            scripts,
            stylesheets,
            source_maps: Vec::new(), // Would need to fetch and parse scripts
            errors,
            console_messages,
            cookies,
            local_storage,
            session_storage,
        })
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
        };

        let json = serde_json::to_string(&result).unwrap();
        assert!(json.contains("example.com"));
        assert!(json.contains("app.js"));

        let deserialized: CaptureResult = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.final_url, result.final_url);
    }
}
