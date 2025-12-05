//! Bundle discovery stage.

#[cfg(feature = "browser")]
use web2local_scraper::{BundleInfo, BundleKind};

#[cfg(feature = "browser")]
use crate::config::ExtractConfig;
#[cfg(feature = "browser")]
use crate::error::Error;

/// Discovers bundles using a headless browser.
#[cfg(feature = "browser")]
pub async fn discover_with_browser(config: &ExtractConfig) -> Result<Vec<BundleInfo>, Error> {
    use web2local_capture::{browser::capture_page, CaptureConfig};

    let browser_config = config.browser.as_ref().expect("browser config should exist");

    let mut capture_config = CaptureConfig::new()
        .headless(true)
        .wait_for_network_idle(true)
        .extra_wait(std::time::Duration::from_secs(browser_config.wait_seconds));

    if browser_config.block_media {
        capture_config = capture_config.fast_mode();
    }

    let result = capture_page(&config.url, &capture_config).await?;

    // Convert captured requests to BundleInfo
    let mut bundles = Vec::new();

    // Process scripts
    for script_url in &result.scripts {
        bundles.push(BundleInfo {
            url: script_url.clone(),
            kind: BundleKind::JavaScript,
            source_map_url: None,
            source_map: None,
        });
    }

    // Process stylesheets
    for css_url in &result.stylesheets {
        bundles.push(BundleInfo {
            url: css_url.clone(),
            kind: BundleKind::Css,
            source_map_url: None,
            source_map: None,
        });
    }

    // Add source maps discovered by the browser
    for map_url in &result.source_maps {
        // Try to find which bundle this belongs to
        // For now, we just note that we found source maps
        log::debug!("Browser discovered source map: {}", map_url);
    }

    Ok(bundles)
}
