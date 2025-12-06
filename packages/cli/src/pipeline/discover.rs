//! Bundle discovery stage.

#[cfg(feature = "browser")]
use indicatif::ProgressBar;
#[cfg(feature = "browser")]
use web2local_asset::CapturedAsset;
#[cfg(feature = "browser")]
use web2local_http::HttpClient;
#[cfg(feature = "browser")]
use web2local_scraper::BundleInfo;

#[cfg(feature = "browser")]
use crate::config::ExtractConfig;
#[cfg(feature = "browser")]
use crate::error::Error;

/// Result of browser-based discovery including bundles, HTML, and static assets.
#[cfg(feature = "browser")]
pub struct BrowserDiscoveryResult {
    /// JavaScript and CSS bundles discovered.
    pub bundles: Vec<BundleInfo>,
    /// The captured HTML document content.
    pub html_document: Option<String>,
    /// Captured static assets (images, fonts, etc.).
    pub static_assets: Vec<CapturedAsset>,
    /// The final URL after any redirects.
    pub final_url: String,
}

/// Truncates a URL for display, keeping the most informative parts.
#[cfg(feature = "browser")]
fn truncate_url(url: &str, max_len: usize) -> String {
    if url.len() <= max_len {
        return url.to_string();
    }

    // Try to extract just the path portion
    if let Ok(parsed) = url::Url::parse(url) {
        let host = parsed.host_str().unwrap_or("");
        let path = parsed.path();

        // If path is short enough, use host + path
        let short = format!("{host}{path}");
        if short.len() <= max_len {
            return short;
        }

        // Otherwise truncate the path
        let available = max_len.saturating_sub(host.len() + 4); // 4 for ".../"
        if available > 10 {
            let path_end = &path[path.len().saturating_sub(available)..];
            return format!("{host}/...{path_end}");
        }
    }

    // Fallback: simple truncation
    format!("...{}", &url[url.len().saturating_sub(max_len - 3)..])
}

/// Discovers bundles using a headless browser with real-time progress updates.
///
/// The browser captures network requests, fetches response bodies for JS/CSS,
/// extracts source map URLs from headers and content, and fetches external source maps.
/// Returns fully-populated `BundleInfo` entries with source maps already parsed,
/// along with the HTML document and any captured static assets.
#[cfg(feature = "browser")]
#[allow(clippy::too_many_lines)]
pub async fn discover_with_browser(
    config: &ExtractConfig,
    http_client: &HttpClient,
    spinner: Option<&ProgressBar>,
) -> Result<BrowserDiscoveryResult, Error> {
    use switchy::unsync::sync::mpsc::unbounded;
    use switchy::unsync::task::spawn;
    use web2local_capture::{CaptureConfig, CaptureProgress, browser::capture_page};

    let browser_config = config
        .browser
        .as_ref()
        .expect("browser config should exist");

    let mut capture_config = CaptureConfig::new()
        .headless(true)
        .timeout(config.timeout)
        .wait_for_network_idle(true)
        .extra_wait(std::time::Duration::from_secs(browser_config.wait_seconds));

    if browser_config.block_media {
        capture_config = capture_config.fast_mode();
    }

    // Apply static capture settings from CLI config
    capture_config.capture_static = config.capture_static;
    capture_config.capture_images = config.capture_images;
    capture_config.capture_fonts = config.capture_fonts;
    capture_config.capture_media = config.capture_media;
    capture_config.capture_external = config.capture_external;
    capture_config.max_asset_size = config.max_asset_size;

    // Create channel for progress updates
    let (tx, mut rx) = unbounded::<CaptureProgress>();

    // Clone values for the spawned task
    let url = config.url.clone();
    let capture_config_clone = capture_config.clone();
    let http_client_clone = http_client.clone();

    // Spawn the capture task
    let capture_handle =
        spawn(
            async move { capture_page(&url, &capture_config_clone, &http_client_clone, tx).await },
        );

    // Process progress updates
    let timeout_secs = config.timeout.as_secs();
    while let Ok(progress) = rx.recv_async().await {
        if let Some(spinner) = spinner {
            let msg = match &progress {
                CaptureProgress::BrowserLaunching => "Launching browser...".to_string(),
                CaptureProgress::BrowserLaunched => "Browser launched".to_string(),
                CaptureProgress::Navigating { url } => {
                    format!("Navigating to {}...", truncate_url(url, 50))
                }
                CaptureProgress::RequestsCaptured {
                    total,
                    scripts,
                    stylesheets,
                } => {
                    format!("Capturing... ({total} requests, {scripts} scripts, {stylesheets} css)")
                }
                CaptureProgress::WaitingForLoad { elapsed_secs, .. } => {
                    format!("Waiting for load... [{elapsed_secs}s/{timeout_secs}s]")
                }
                CaptureProgress::PageLoaded => "Page loaded".to_string(),
                CaptureProgress::ExtraWait { remaining_secs } => {
                    format!("Waiting {remaining_secs}s for dynamic content...")
                }
                CaptureProgress::FetchingBodies { completed, total } => {
                    format!("Fetching response bodies... [{completed}/{total}]")
                }
                CaptureProgress::FetchingSourceMaps { completed, total } => {
                    format!("Fetching source maps... [{completed}/{total}]")
                }
                CaptureProgress::Done => "Capture complete".to_string(),
            };
            spinner.set_message(msg);
        }

        if matches!(progress, CaptureProgress::Done) {
            break;
        }
    }

    // Wait for the capture task to complete
    let result = capture_handle.await.map_err(|e| {
        Error::Capture(web2local_capture::Error::BrowserLaunch(format!(
            "Task join error: {e}"
        )))
    })??;

    // Browser capture already fetched response bodies, extracted source map URLs,
    // and fetched/parsed source maps - return the fully-populated bundles directly
    log::debug!(
        "Browser capture returned {} bundles ({} with source maps), {} static assets",
        result.bundles.len(),
        result
            .bundles
            .iter()
            .filter(|b| b.source_map.is_some())
            .count(),
        result.static_assets.len()
    );

    Ok(BrowserDiscoveryResult {
        bundles: result.bundles,
        html_document: result.html_document,
        static_assets: result.static_assets,
        final_url: result.final_url,
    })
}
