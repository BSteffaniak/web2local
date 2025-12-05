//! Bundle discovery stage.

#[cfg(feature = "browser")]
use indicatif::ProgressBar;
#[cfg(feature = "browser")]
use web2local_scraper::{BundleInfo, BundleKind, Scraper};

#[cfg(feature = "browser")]
use crate::config::ExtractConfig;
#[cfg(feature = "browser")]
use crate::error::Error;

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
/// After capturing script URLs from the browser, uses the scraper to fetch
/// each script and discover its source map URL.
#[cfg(feature = "browser")]
#[allow(clippy::too_many_lines)]
pub async fn discover_with_browser(
    config: &ExtractConfig,
    scraper: &Scraper,
    spinner: Option<&ProgressBar>,
) -> Result<Vec<BundleInfo>, Error> {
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

    // Create channel for progress updates
    let (tx, mut rx) = unbounded::<CaptureProgress>();

    // Clone values for the spawned task
    let url = config.url.clone();
    let capture_config_clone = capture_config.clone();

    // Spawn the capture task
    let capture_handle = spawn(async move { capture_page(&url, &capture_config_clone, tx).await });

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

    // Now fetch each bundle to discover source maps
    if let Some(spinner) = spinner {
        spinner.set_message("Discovering source maps...");
    }

    let mut bundles = Vec::new();

    // Process scripts - fetch each to find sourceMappingURL
    for script_url in &result.scripts {
        match scraper
            .discover_bundle(script_url, BundleKind::JavaScript)
            .await
        {
            Ok(bundle) => {
                log::debug!(
                    "Script {}: source_map_url = {:?}",
                    script_url,
                    bundle.source_map_url
                );
                bundles.push(bundle);
            }
            Err(e) => {
                log::warn!("Failed to fetch script {script_url}: {e}");
                // Still add the bundle without source map info
                bundles.push(BundleInfo {
                    url: script_url.clone(),
                    kind: BundleKind::JavaScript,
                    source_map_url: None,
                    source_map: None,
                });
            }
        }
    }

    // Process stylesheets - fetch each to find sourceMappingURL
    for css_url in &result.stylesheets {
        match scraper.discover_bundle(css_url, BundleKind::Css).await {
            Ok(bundle) => {
                log::debug!(
                    "Stylesheet {}: source_map_url = {:?}",
                    css_url,
                    bundle.source_map_url
                );
                bundles.push(bundle);
            }
            Err(e) => {
                log::warn!("Failed to fetch stylesheet {css_url}: {e}");
                // Still add the bundle without source map info
                bundles.push(BundleInfo {
                    url: css_url.clone(),
                    kind: BundleKind::Css,
                    source_map_url: None,
                    source_map: None,
                });
            }
        }
    }

    Ok(bundles)
}
