//! Source map fetching stage.

use web2local_scraper::{BundleInfo, Scraper};
use web2local_sourcemap::SourceMap;

use crate::error::Error;

/// Fetches the source map for a bundle.
///
/// # Errors
///
/// Returns an error if the source map cannot be fetched or parsed.
pub async fn fetch_source_map(scraper: &Scraper, bundle: &BundleInfo) -> Result<SourceMap, Error> {
    // If the source map is already inline, return it
    if let Some(ref map) = bundle.source_map {
        return Ok(map.clone());
    }

    // Otherwise, fetch it from the URL
    if let Some(ref map_url) = bundle.source_map_url {
        let map = scraper.fetch_source_map(map_url).await?;
        return Ok(map);
    }

    // No source map available
    Err(Error::NoSourceMaps)
}
