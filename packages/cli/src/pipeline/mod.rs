//! Extraction pipeline orchestration.
//!
//! The pipeline coordinates all stages of source map extraction:
//! 1. Discover bundles from the page
//! 2. Partition bundles (with/without source maps)
//! 3. Save bundles without source maps to `_bundles/`
//! 4. Fetch source maps for bundles that have them
//! 5. Extract source files (per-bundle directories)
//! 6. Analyze dependencies and detect versions
//! 7. Generate stubs for missing modules
//! 8. Generate bundle stub entry point
//! 9. Generate config files

mod analyze;
mod discover;
mod extract;
mod fetch;
mod generate;
mod stubs;

use std::collections::BTreeMap;
use std::path::PathBuf;

use web2local_reconstructor::{BundleType, SavedBundle, save_bundles};
use web2local_scraper::{BundleInfo, BundleKind, Scraper, get_bundle_name};
use web2local_sourcemap::{ExtractedFile, SourceMap};

use crate::config::ExtractConfig;
use crate::error::Error;
use crate::output::{
    create_progress_bar, create_spinner, print_info, print_success, print_warning,
};

pub use analyze::AnalysisResult;
pub use stubs::ExtractedBundleInfo;

/// Internal result from discovery stage.
struct DiscoveryResult {
    /// JavaScript and CSS bundles discovered.
    bundles: Vec<BundleInfo>,
    /// The captured HTML document content (browser mode only).
    #[cfg(feature = "browser")]
    html_document: Option<String>,
    /// Captured static assets (browser mode only).
    #[cfg(feature = "browser")]
    static_assets: Vec<web2local_asset::CapturedAsset>,
    /// The final URL after any redirects.
    #[cfg(feature = "browser")]
    final_url: Option<String>,
}

/// Statistics collected during the pipeline.
#[derive(Debug, Clone, Default)]
pub struct PipelineStats {
    /// Number of bundles discovered.
    pub bundles_found: usize,

    /// Number of bundles with source maps.
    pub bundles_with_maps: usize,

    /// Number of bundles saved to `_bundles/` (without source maps).
    pub bundles_saved: usize,

    /// Total bytes of saved bundles.
    pub bundles_saved_bytes: u64,

    /// Total source files found.
    pub source_files: usize,

    /// Files written to disk.
    pub files_written: usize,

    /// Files skipped (unchanged).
    pub files_skipped: usize,

    /// Number of stubs generated.
    pub stubs_generated: usize,

    /// Number of static assets captured.
    #[cfg(feature = "browser")]
    pub static_assets_captured: usize,

    /// Total bytes of static assets.
    #[cfg(feature = "browser")]
    pub static_assets_bytes: u64,
}

/// Result of running the full pipeline.
#[derive(Debug, Clone)]
pub struct PipelineResult {
    /// Source URL that was extracted.
    pub source_url: String,

    /// Output directory.
    pub output_dir: PathBuf,

    /// Statistics.
    pub stats: PipelineStats,

    /// Dependencies detected (name -> version).
    pub dependencies: BTreeMap<String, String>,

    /// Config files generated.
    pub generated_files: Vec<String>,

    /// Warnings encountered.
    pub warnings: Vec<String>,

    /// Errors encountered (non-fatal).
    pub errors: Vec<String>,
}

/// The extraction pipeline.
pub struct Pipeline {
    config: ExtractConfig,
    scraper: Scraper,
}

impl Pipeline {
    /// Creates a new pipeline with the given configuration.
    #[must_use]
    pub fn new(config: ExtractConfig) -> Self {
        // Create HTTP client with caching and configured timeout
        let http_config = web2local_http::HttpClientConfig {
            cache_dir: Some(config.cache_dir.clone()),
            timeout: config.timeout,
            ..Default::default()
        };
        let http_client = web2local_http::HttpClient::new(http_config);
        let scraper = Scraper::new(http_client);

        Self { config, scraper }
    }

    /// Runs the full extraction pipeline.
    ///
    /// # Errors
    ///
    /// Returns an error if any critical stage fails.
    #[allow(clippy::too_many_lines)]
    pub async fn run(&self) -> Result<PipelineResult, Error> {
        let mut result = PipelineResult {
            source_url: self.config.url.clone(),
            output_dir: self.config.output_dir.clone(),
            stats: PipelineStats::default(),
            dependencies: BTreeMap::new(),
            generated_files: Vec::new(),
            warnings: Vec::new(),
            errors: Vec::new(),
        };

        // Stage 1: Discover bundles (and static assets in browser mode)
        let discovery = self.discover_bundles(&mut result).await?;
        if discovery.bundles.is_empty() {
            return Err(Error::NoBundles);
        }

        // Stage 1b: Write static assets (browser mode only)
        #[cfg(feature = "browser")]
        if self.config.use_browser() {
            self.write_static_assets(&discovery, &mut result)?;
        }

        // Stage 2: Partition bundles into those with and without source maps
        let (bundles_with_maps, bundles_without_maps): (Vec<_>, Vec<_>) = discovery
            .bundles
            .iter()
            .cloned()
            .partition(|b| b.source_map_url.is_some() || b.source_map.is_some());

        result.stats.bundles_with_maps = bundles_with_maps.len();

        // Stage 3: Save bundles WITHOUT source maps to _bundles/ (always)
        // Also save bundles WITH source maps if --save-bundles flag is set
        let mut saved_bundles = self.save_minified_bundles(
            &bundles_without_maps,
            if self.config.save_all_bundles {
                Some(&bundles_with_maps)
            } else {
                None
            },
            &mut result,
        )?;

        // Stage 4: Fetch source maps for bundles that have them
        let source_maps = if bundles_with_maps.is_empty() {
            Vec::new()
        } else {
            self.fetch_source_maps(&bundles_with_maps, &mut result)
                .await
        };

        // Check if we have anything to output
        if source_maps.is_empty() && saved_bundles.is_empty() {
            return Err(Error::NoBundles);
        }

        // If no source maps but we saved bundles, that's just a warning
        if source_maps.is_empty() && !saved_bundles.is_empty() {
            result
                .warnings
                .push("No source maps found - saved minified bundles as fallback".to_string());
        }

        // Stage 5: Extract files from source maps (per-bundle directories)
        let (extraction_result, extracted_bundle_infos) = if source_maps.is_empty() {
            (
                extract::ExtractionResult {
                    files: Vec::new(),
                    total_files: 0,
                    files_written: 0,
                    files_skipped: 0,
                    empty_bundles: Vec::new(),
                },
                Vec::new(),
            )
        } else {
            self.extract_files(&source_maps, &discovery.bundles, &mut result)?
        };

        // Stage 5b: Save fallback bundles for source maps with no content
        // These are bundles that had source maps but the maps contained no sourcesContent
        if !extraction_result.empty_bundles.is_empty() {
            let fallback_saved =
                self.save_fallback_bundles(&extraction_result.empty_bundles, &mut result)?;
            // Add fallback bundles to saved_bundles for downstream processing
            saved_bundles.extend(fallback_saved);
        }

        // Stage 6: Analyze dependencies and versions (if enabled and we have files)
        let analysis = if self.config.analyze && !extraction_result.files.is_empty() {
            Some(self.analyze_files(&extraction_result.files, &mut result))
        } else {
            None
        };

        // Stage 7: Generate module stubs (if enabled)
        if self.config.generate_stubs
            && let Some(ref analysis) = analysis
        {
            self.generate_module_stubs(analysis, &mut result)?;
        }

        // Stage 8: Generate bundle stub entry point (if we have saved bundles or extracted bundles)
        if !saved_bundles.is_empty() || !extracted_bundle_infos.is_empty() {
            self.generate_bundle_stubs(&saved_bundles, &extracted_bundle_infos, &mut result);
        }

        // Stage 9: Generate config files (if enabled)
        if self.config.generate_configs {
            self.generate_configs(analysis.as_ref(), &mut result)?;
        }

        Ok(result)
    }

    /// Stage 1: Discover bundles from the page.
    async fn discover_bundles(
        &self,
        result: &mut PipelineResult,
    ) -> Result<DiscoveryResult, Error> {
        let spinner = if self.config.json_output {
            None
        } else {
            Some(create_spinner("Discovering bundles..."))
        };

        #[cfg(feature = "browser")]
        let discovery = if self.config.use_browser() {
            let browser_result = discover::discover_with_browser(
                &self.config,
                self.scraper.client(),
                spinner.as_ref(),
            )
            .await?;

            DiscoveryResult {
                bundles: browser_result.bundles,
                html_document: browser_result.html_document,
                static_assets: browser_result.static_assets,
                final_url: Some(browser_result.final_url),
            }
        } else {
            let bundles = self.scraper.scrape_page(&self.config.url).await?;
            DiscoveryResult {
                bundles,
                html_document: None,
                static_assets: Vec::new(),
                final_url: None,
            }
        };

        #[cfg(not(feature = "browser"))]
        let discovery = {
            let bundles = self.scraper.scrape_page(&self.config.url).await?;
            DiscoveryResult { bundles }
        };

        result.stats.bundles_found = discovery.bundles.len();

        if let Some(spinner) = spinner {
            spinner.finish_with_message(format!("Found {} bundles", discovery.bundles.len()));
        }

        Ok(discovery)
    }

    /// Stage 1b: Write static assets and HTML document to disk (browser mode only).
    ///
    /// Creates the following structure:
    /// - `_server/static/` - Contains all static assets and captured HTML
    /// - `_server/static/index.html` - Full captured HTML with rewritten URLs
    /// - `_server/manifest.json` - Capture metadata
    /// - `index.html` (root) - Clean HTML for Vite development
    #[cfg(feature = "browser")]
    fn write_static_assets(
        &self,
        discovery: &DiscoveryResult,
        result: &mut PipelineResult,
    ) -> Result<(), Error> {
        use web2local_asset::rewrite_html_urls;

        use crate::pipeline::generate::{ServerManifest, generate_clean_html};

        if self.config.dry_run {
            let asset_count = discovery.static_assets.len();
            let has_html = discovery.html_document.is_some();
            if !self.config.json_output && (asset_count > 0 || has_html) {
                print_info(&format!(
                    "Would write {} static assets{}",
                    asset_count,
                    if has_html { " + index.html" } else { "" }
                ));
            }
            return Ok(());
        }

        let spinner = if self.config.json_output {
            None
        } else {
            Some(create_spinner("Writing static assets..."))
        };

        // Create _server/static directory
        let server_dir = self.config.output_dir.join("_server");
        let static_dir = server_dir.join("static");
        std::fs::create_dir_all(&static_dir)?;

        let mut assets_written = 0;
        let mut bytes_written: u64 = 0;

        // Get base URL for URL rewriting
        let base_url = discovery.final_url.as_deref().unwrap_or(&self.config.url);

        // Write captured HTML to _server/static/index.html (with URL rewriting)
        if let Some(ref html) = discovery.html_document {
            // Rewrite URLs in the HTML to point to local paths
            let rewritten_html = rewrite_html_urls(html, base_url);

            let html_path = static_dir.join("index.html");
            std::fs::write(&html_path, &rewritten_html)?;

            #[allow(clippy::cast_possible_truncation)]
            {
                bytes_written += rewritten_html.len() as u64;
            }

            log::debug!(
                "Wrote _server/static/index.html ({} bytes)",
                rewritten_html.len()
            );
        }

        // Write static assets to _server/static/
        for asset in &discovery.static_assets {
            let asset_path = static_dir.join(&asset.local_path);

            // Create parent directories
            if let Some(parent) = asset_path.parent() {
                std::fs::create_dir_all(parent)?;
            }

            // Write content
            if let Some(bytes) = &asset.content_bytes {
                std::fs::write(&asset_path, bytes.as_slice())?;
                #[allow(clippy::cast_possible_truncation)]
                {
                    bytes_written += bytes.len() as u64;
                }
            } else if let Some(text) = &asset.content_text {
                std::fs::write(&asset_path, text.as_bytes())?;
                #[allow(clippy::cast_possible_truncation)]
                {
                    bytes_written += text.len() as u64;
                }
            }

            assets_written += 1;
            log::debug!(
                "Wrote _server/static/{} ({} bytes)",
                asset.local_path,
                asset.size
            );
        }

        // Generate _server/manifest.json
        let manifest = ServerManifest::new(
            self.config.hostname.clone(),
            self.config.url.clone(),
            assets_written,
            bytes_written,
        );
        let manifest_path = server_dir.join("manifest.json");
        let manifest_json = manifest
            .to_json()
            .map_err(|e| Error::Io(std::io::Error::other(e)))?;
        std::fs::write(&manifest_path, manifest_json)?;
        log::debug!("Wrote _server/manifest.json");

        // Generate clean root index.html for Vite development
        // Extract metadata from captured HTML and bundles
        let html_metadata = extract_html_metadata(discovery);
        let clean_html = generate_clean_html(&html_metadata);
        let root_html_path = self.config.output_dir.join("index.html");
        std::fs::write(&root_html_path, &clean_html)?;
        log::debug!("Wrote index.html (clean, {} bytes)", clean_html.len());

        result.stats.static_assets_captured = assets_written;
        result.stats.static_assets_bytes = bytes_written;

        if let Some(spinner) = spinner {
            if assets_written > 0 || discovery.html_document.is_some() {
                spinner.finish_with_message(format!(
                    "Wrote {assets_written} static assets to _server/static/ ({bytes_written} bytes)"
                ));
            } else {
                spinner.finish_with_message("No static assets to write");
            }
        }

        Ok(())
    }

    /// Stage 3: Save bundles without source maps to `_bundles/`.
    ///
    /// Optionally also saves bundles with source maps if `--save-bundles` is set.
    fn save_minified_bundles(
        &self,
        bundles_without_maps: &[BundleInfo],
        bundles_with_maps: Option<&[BundleInfo]>,
        result: &mut PipelineResult,
    ) -> Result<Vec<SavedBundle>, Error> {
        // Collect all bundles to save
        let mut bundles_to_save: Vec<(String, BundleType, String)> = Vec::new();

        for bundle in bundles_without_maps {
            if let Some(ref content) = bundle.bundle_content {
                let bundle_type = match bundle.kind {
                    BundleKind::JavaScript => BundleType::Script,
                    BundleKind::Css => BundleType::Stylesheet,
                };
                bundles_to_save.push((bundle.url.clone(), bundle_type, content.clone()));
            }
        }

        // Also save bundles with maps if flag is set
        if let Some(with_maps) = bundles_with_maps {
            for bundle in with_maps {
                if let Some(ref content) = bundle.bundle_content {
                    let bundle_type = match bundle.kind {
                        BundleKind::JavaScript => BundleType::Script,
                        BundleKind::Css => BundleType::Stylesheet,
                    };
                    bundles_to_save.push((bundle.url.clone(), bundle_type, content.clone()));
                }
            }
        }

        if bundles_to_save.is_empty() {
            return Ok(Vec::new());
        }

        if self.config.dry_run {
            // In dry run, just report what would be saved
            if !self.config.json_output {
                print_info(&format!(
                    "Would save {} bundles to _bundles/",
                    bundles_to_save.len()
                ));
            }
            return Ok(Vec::new());
        }

        let spinner = if self.config.json_output {
            None
        } else {
            Some(create_spinner("Saving minified bundles..."))
        };

        let save_result = save_bundles(&bundles_to_save, &self.config.output_dir)?;

        result.stats.bundles_saved = save_result.saved.len();
        result.stats.bundles_saved_bytes = save_result.bytes_written;

        for error in &save_result.errors {
            result.errors.push(error.clone());
        }

        if let Some(spinner) = spinner {
            if save_result.saved.is_empty() {
                spinner.finish_with_message("No bundles to save");
            } else {
                spinner.finish_with_message(format!(
                    "Saved {} bundles to _bundles/ ({} bytes)",
                    save_result.saved.len(),
                    save_result.bytes_written
                ));
            }
        }

        Ok(save_result.saved)
    }

    /// Stage 5b: Save fallback bundles for source maps with no content.
    ///
    /// When a bundle has a source map but the map contains no `sourcesContent`,
    /// we save the minified bundle as a fallback so the content isn't lost.
    fn save_fallback_bundles(
        &self,
        empty_bundles: &[BundleInfo],
        result: &mut PipelineResult,
    ) -> Result<Vec<SavedBundle>, Error> {
        if empty_bundles.is_empty() {
            return Ok(Vec::new());
        }

        // Emit warnings for each fallback bundle
        for bundle in empty_bundles {
            let msg = format!(
                "Bundle {} had source map but no source content - saving minified bundle as fallback",
                bundle.url
            );
            result.warnings.push(msg.clone());
            if !self.config.json_output {
                print_warning(&msg);
            }
        }

        // Collect bundles to save
        let mut bundles_to_save: Vec<(String, BundleType, String)> = Vec::new();

        for bundle in empty_bundles {
            if let Some(ref content) = bundle.bundle_content {
                let bundle_type = match bundle.kind {
                    BundleKind::JavaScript => BundleType::Script,
                    BundleKind::Css => BundleType::Stylesheet,
                };
                bundles_to_save.push((bundle.url.clone(), bundle_type, content.clone()));
            }
        }

        if bundles_to_save.is_empty() || self.config.dry_run {
            return Ok(Vec::new());
        }

        let save_result = save_bundles(&bundles_to_save, &self.config.output_dir)?;

        // Update stats
        result.stats.bundles_saved += save_result.saved.len();
        result.stats.bundles_saved_bytes += save_result.bytes_written;

        for error in &save_result.errors {
            result.errors.push(error.clone());
        }

        if !self.config.json_output && !save_result.saved.is_empty() {
            print_success(&format!(
                "Saved {} fallback bundles to _bundles/ ({} bytes)",
                save_result.saved.len(),
                save_result.bytes_written
            ));
        }

        Ok(save_result.saved)
    }

    /// Stage 4: Fetch source maps for bundles that have them.
    ///
    /// In browser mode, source maps are already fetched during capture,
    /// so this stage just extracts them from the bundles.
    #[allow(clippy::unused_async)]
    async fn fetch_source_maps(
        &self,
        bundles_with_maps: &[BundleInfo],
        result: &mut PipelineResult,
    ) -> Vec<(BundleInfo, SourceMap)> {
        if bundles_with_maps.is_empty() {
            if !self.config.json_output {
                print_warning("No source maps found in any bundles");
            }
            return Vec::new();
        }

        if !self.config.json_output {
            print_success(&format!(
                "Found {} bundles with source maps",
                bundles_with_maps.len()
            ));
        }

        let mut source_maps = Vec::new();

        // In browser mode, source maps are already populated
        #[cfg(feature = "browser")]
        if self.config.use_browser() {
            for bundle in bundles_with_maps {
                if let Some(map) = bundle.source_map.clone() {
                    source_maps.push((bundle.clone(), map));
                }
            }
            return source_maps;
        }

        // In scraper mode, fetch source maps
        for bundle in bundles_with_maps {
            match fetch::fetch_source_map(&self.scraper, bundle).await {
                Ok(map) => {
                    source_maps.push((bundle.clone(), map));
                }
                Err(e) => {
                    let msg = format!("Failed to fetch source map for {}: {e}", bundle.url);
                    result.errors.push(msg.clone());
                    if !self.config.json_output && self.config.verbose {
                        print_warning(&msg);
                    }
                }
            }
        }

        source_maps
    }

    /// Stage 5: Extract files from source maps (per-bundle directories).
    ///
    /// Returns:
    /// - `ExtractionResult` with extracted files and empty bundles
    /// - `Vec<ExtractedBundleInfo>` for bundle stub generation
    fn extract_files(
        &self,
        source_maps: &[(BundleInfo, SourceMap)],
        bundles: &[BundleInfo],
        result: &mut PipelineResult,
    ) -> Result<(extract::ExtractionResult, Vec<ExtractedBundleInfo>), Error> {
        let progress = if self.config.json_output {
            None
        } else {
            Some(create_progress_bar(
                source_maps.len() as u64,
                "Extracting files",
            ))
        };

        let extraction_result =
            extract::extract_all(source_maps, bundles, &self.config, progress.as_ref())?;

        if let Some(pb) = progress {
            pb.finish_and_clear();
        }

        result.stats.source_files = extraction_result.total_files;
        result.stats.files_written = extraction_result.files_written;
        result.stats.files_skipped = extraction_result.files_skipped;

        if !self.config.json_output {
            print_success(&format!(
                "Extracted {} files ({} written, {} skipped)",
                extraction_result.total_files,
                extraction_result.files_written,
                extraction_result.files_skipped
            ));
        }

        // Build ExtractedBundleInfo for each bundle
        let extracted_bundle_infos: Vec<ExtractedBundleInfo> = source_maps
            .iter()
            .map(|(bundle, _)| {
                let bundle_name = get_bundle_name(&bundle.url);
                ExtractedBundleInfo {
                    bundle_name,
                    entry_point: None, // Will be detected by stubs generation
                }
            })
            .collect();

        Ok((extraction_result, extracted_bundle_infos))
    }

    /// Stage 4: Analyze dependencies and detect versions.
    fn analyze_files(
        &self,
        files: &[ExtractedFile],
        result: &mut PipelineResult,
    ) -> AnalysisResult {
        let spinner = if self.config.json_output {
            None
        } else {
            Some(create_spinner("Analyzing dependencies..."))
        };

        let analysis = analyze::analyze_dependencies(files);

        // Populate result with dependencies
        for (name, info) in &analysis.dependencies {
            let version = info.version.as_deref().unwrap_or("*").to_string();
            result.dependencies.insert(name.clone(), version);
        }

        if let Some(spinner) = spinner {
            spinner.finish_with_message(format!(
                "Detected {} dependencies",
                analysis.dependencies.len()
            ));
        }

        analysis
    }

    /// Stage 7: Generate stubs for missing modules.
    fn generate_module_stubs(
        &self,
        analysis: &AnalysisResult,
        result: &mut PipelineResult,
    ) -> Result<(), Error> {
        if self.config.dry_run {
            return Ok(());
        }

        let spinner = if self.config.json_output {
            None
        } else {
            Some(create_spinner("Generating module stubs..."))
        };

        let stub_result = stubs::generate_module_stubs(analysis, &self.config)?;
        result.stats.stubs_generated = stub_result.stubs_written;

        if let Some(spinner) = spinner {
            if stub_result.stubs_written > 0 {
                spinner
                    .finish_with_message(format!("Generated {} stubs", stub_result.stubs_written));
            } else {
                spinner.finish_with_message("No stubs needed");
            }
        }

        Ok(())
    }

    /// Stage 8: Generate bundle stub entry point.
    fn generate_bundle_stubs(
        &self,
        saved_bundles: &[SavedBundle],
        extracted_bundles: &[ExtractedBundleInfo],
        result: &mut PipelineResult,
    ) {
        if self.config.dry_run {
            return;
        }

        let spinner = if self.config.json_output {
            None
        } else {
            Some(create_spinner("Generating entry point..."))
        };

        let stub_result =
            stubs::generate_bundle_stubs(saved_bundles, extracted_bundles, &self.config);

        if let Some(spinner) = spinner {
            if stub_result.stubs_generated > 0 {
                spinner.finish_with_message(format!(
                    "Generated entry point: {}",
                    stub_result.entry_point_path.display()
                ));
            } else {
                spinner.finish_with_message("No entry point needed");
            }
        }

        for error in stub_result.errors {
            result.errors.push(error);
        }
    }

    /// Stage 9: Generate config files.
    fn generate_configs(
        &self,
        analysis: Option<&AnalysisResult>,
        result: &mut PipelineResult,
    ) -> Result<(), Error> {
        if self.config.dry_run {
            return Ok(());
        }

        let spinner = if self.config.json_output {
            None
        } else {
            Some(create_spinner("Generating config files..."))
        };

        let generate_result = generate::generate_configs(analysis, &self.config)?;

        for file in &generate_result.files_written {
            result.generated_files.push(file.clone());
        }

        if let Some(spinner) = spinner {
            if generate_result.files_written.is_empty() {
                spinner.finish_with_message("No config files generated");
            } else {
                spinner.finish_with_message(format!(
                    "Generated {} config files",
                    generate_result.files_written.len()
                ));
            }
        }

        Ok(())
    }
}

/// Checks if the output directory exists and handles overwrite logic.
///
/// # Errors
///
/// Returns an error if the directory exists and the user doesn't want to overwrite.
pub fn check_output_directory(config: &ExtractConfig) -> Result<(), Error> {
    if config.output_dir.exists() {
        if config.overwrite {
            if !config.json_output {
                print_info(&format!(
                    "Overwriting existing directory: {}",
                    config.output_dir.display()
                ));
            }
            std::fs::remove_dir_all(&config.output_dir)?;
            return Ok(());
        }

        if config.json_output {
            // In JSON mode, don't prompt - just error
            return Err(Error::OutputExists(config.output_dir.display().to_string()));
        }

        // Interactive prompt
        if !crate::output::prompt_overwrite(&config.output_dir.display().to_string()) {
            return Err(Error::Cancelled);
        }

        // User said yes - delete the existing directory
        std::fs::remove_dir_all(&config.output_dir)?;
    }

    Ok(())
}

/// Extracts the local path from a bundle URL.
///
/// For example:
/// - `https://example.com/navigation/index.js` -> `navigation/index.js`
/// - `https://cdn.example.com/bundles/app.js` -> `bundles/app.js`
#[cfg(feature = "browser")]
fn get_bundle_local_path(url: &str) -> String {
    url::Url::parse(url).map_or_else(
        |_| {
            // Fallback: just use the URL as-is, removing any protocol
            url.trim_start_matches("https://")
                .trim_start_matches("http://")
                .to_string()
        },
        |parsed| {
            let path = parsed.path();
            // Remove leading slash
            path.trim_start_matches('/').to_string()
        },
    )
}

/// Extracts metadata from captured HTML for generating clean HTML.
#[cfg(feature = "browser")]
fn extract_html_metadata(discovery: &DiscoveryResult) -> generate::HtmlMetadata {
    use crate::pipeline::generate::{BundleEntry, HtmlMetadata, LinkTag};

    let mut metadata = HtmlMetadata::default();

    // Extract title and meta tags from captured HTML
    if let Some(ref html) = discovery.html_document {
        // Extract title
        if let Some(start) = html.find("<title>")
            && let Some(end) = html[start..].find("</title>")
        {
            let title_start = start + 7; // len("<title>")
            let title_end = start + end;
            if title_end > title_start {
                metadata.title = Some(html[title_start..title_end].to_string());
            }
        }

        // Extract meta tags we want to preserve
        // These are SEO-relevant meta tags
        let preserve_meta = [
            "description",
            "keywords",
            "author",
            "robots",
            "og:title",
            "og:description",
            "og:image",
            "og:type",
            "og:site_name",
            "og:url",
            "twitter:card",
            "twitter:title",
            "twitter:description",
            "twitter:image",
            "twitter:domain",
            "twitter:url",
            "apple-itunes-app",
            "google-site-verification",
            "msvalidate.01",
            "yandex-verification",
        ];

        for name in preserve_meta {
            // Try both name= and property= attributes
            for attr in ["name", "property"] {
                let pattern = format!("{attr}=\"{name}\"");
                if let Some(pos) = html.find(&pattern) {
                    // Find the content attribute
                    let tag_start = html[..pos].rfind('<').unwrap_or(0);
                    let tag_end = html[pos..].find('>').map_or(html.len(), |e| pos + e);
                    let tag = &html[tag_start..tag_end];

                    if let Some(content_start) = tag.find("content=\"") {
                        let value_start = content_start + 9;
                        if let Some(value_end) = tag[value_start..].find('"') {
                            let content = &tag[value_start..value_start + value_end];
                            metadata
                                .meta_tags
                                .insert(name.to_string(), content.to_string());
                        }
                    }
                }
            }
        }

        // Add standard link tags for favicons/manifest
        if html.contains("favicon.ico") {
            metadata.link_tags.push(LinkTag {
                rel: "shortcut icon".to_string(),
                href: "/shared/favicons/favicon.ico".to_string(),
                tag_type: None,
                crossorigin: None,
            });
        }
        if html.contains("icon_192x192.png") {
            metadata.link_tags.push(LinkTag {
                rel: "apple-touch-icon".to_string(),
                href: "/shared/favicons/icon_192x192.png".to_string(),
                tag_type: None,
                crossorigin: None,
            });
        }
        if html.contains("manifest.json") {
            metadata.link_tags.push(LinkTag {
                rel: "manifest".to_string(),
                href: "/manifest.json".to_string(),
                tag_type: None,
                crossorigin: Some("use-credentials".to_string()),
            });
        }
    }

    // Add entry point bundles from discovered bundles
    // We look for JavaScript bundles that appear to be entry points
    for bundle in &discovery.bundles {
        if bundle.source_map.is_some() || bundle.source_map_url.is_some() {
            // This bundle has a source map - it's likely a main bundle
            let local_path = get_bundle_local_path(&bundle.url);
            let is_script = matches!(bundle.kind, web2local_scraper::BundleKind::JavaScript);

            metadata.bundles.push(BundleEntry {
                local_path: format!("_bundles/{local_path}"),
                is_script,
            });
        }
    }

    // If no bundles with source maps, fall back to all bundles
    if metadata.bundles.is_empty() {
        for bundle in &discovery.bundles {
            let local_path = get_bundle_local_path(&bundle.url);
            let is_script = matches!(bundle.kind, web2local_scraper::BundleKind::JavaScript);

            metadata.bundles.push(BundleEntry {
                local_path: format!("_bundles/{local_path}"),
                is_script,
            });
        }
    }

    metadata
}
