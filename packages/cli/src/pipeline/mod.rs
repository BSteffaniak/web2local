//! Extraction pipeline orchestration.
//!
//! The pipeline coordinates all stages of source map extraction:
//! 1. Discover bundles from the page
//! 2. Fetch source maps
//! 3. Extract source files
//! 4. Analyze dependencies and detect versions
//! 5. Generate stubs for missing modules
//! 6. Generate config files

mod analyze;
mod discover;
mod extract;
mod fetch;
mod generate;
mod stubs;

use std::collections::BTreeMap;
use std::path::PathBuf;

use web2local_scraper::{BundleInfo, Scraper};
use web2local_sourcemap::{ExtractedFile, SourceMap};

use crate::config::ExtractConfig;
use crate::error::Error;
use crate::output::{
    create_progress_bar, create_spinner, print_info, print_success, print_warning,
};

pub use analyze::AnalysisResult;

/// Statistics collected during the pipeline.
#[derive(Debug, Clone, Default)]
pub struct PipelineStats {
    /// Number of bundles discovered.
    pub bundles_found: usize,

    /// Number of bundles with source maps.
    pub bundles_with_maps: usize,

    /// Total source files found.
    pub source_files: usize,

    /// Files written to disk.
    pub files_written: usize,

    /// Files skipped (unchanged).
    pub files_skipped: usize,

    /// Number of stubs generated.
    pub stubs_generated: usize,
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

        // Stage 1: Discover bundles
        let bundles = self.discover_bundles(&mut result).await?;
        if bundles.is_empty() {
            return Err(Error::NoBundles);
        }

        // Stage 2: Fetch source maps
        let source_maps = self.fetch_source_maps(&bundles, &mut result).await;
        if source_maps.is_empty() {
            return Err(Error::NoSourceMaps);
        }

        // Stage 3: Extract files
        let extracted_files = self.extract_files(&source_maps, &bundles, &mut result)?;

        // Stage 4: Analyze dependencies and versions (if enabled)
        let analysis = if self.config.analyze {
            Some(self.analyze_files(&extracted_files, &mut result))
        } else {
            None
        };

        // Stage 5: Generate stubs (if enabled)
        if self.config.generate_stubs
            && let Some(ref analysis) = analysis
        {
            self.generate_stubs(analysis, &mut result)?;
        }

        // Stage 6: Generate config files (if enabled)
        if self.config.generate_configs
            && let Some(ref analysis) = analysis
        {
            self.generate_configs(analysis, &mut result)?;
        }

        Ok(result)
    }

    /// Stage 1: Discover bundles from the page.
    async fn discover_bundles(
        &self,
        result: &mut PipelineResult,
    ) -> Result<Vec<BundleInfo>, Error> {
        let spinner = if self.config.json_output {
            None
        } else {
            Some(create_spinner("Discovering bundles..."))
        };

        #[cfg(feature = "browser")]
        let bundles = if self.config.use_browser() {
            discover::discover_with_browser(&self.config, self.scraper.client(), spinner.as_ref())
                .await?
        } else {
            self.scraper.scrape_page(&self.config.url).await?
        };

        #[cfg(not(feature = "browser"))]
        let bundles = self.scraper.scrape_page(&self.config.url).await?;

        result.stats.bundles_found = bundles.len();

        if let Some(spinner) = spinner {
            spinner.finish_with_message(format!("Found {} bundles", bundles.len()));
        }

        Ok(bundles)
    }

    /// Stage 2: Fetch source maps for all bundles.
    ///
    /// In browser mode, source maps are already fetched during capture,
    /// so this stage just extracts them from the bundles.
    #[allow(clippy::unused_async)]
    async fn fetch_source_maps(
        &self,
        bundles: &[BundleInfo],
        result: &mut PipelineResult,
    ) -> Vec<(BundleInfo, SourceMap)> {
        // Filter to bundles that have source maps
        let bundles_with_maps: Vec<_> = bundles
            .iter()
            .filter(|b| b.source_map_url.is_some() || b.source_map.is_some())
            .cloned()
            .collect();

        result.stats.bundles_with_maps = bundles_with_maps.len();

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
                    source_maps.push((bundle, map));
                }
            }
            return source_maps;
        }

        // In scraper mode, fetch source maps
        for bundle in bundles_with_maps {
            match fetch::fetch_source_map(&self.scraper, &bundle).await {
                Ok(map) => {
                    source_maps.push((bundle, map));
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

    /// Stage 3: Extract files from source maps.
    fn extract_files(
        &self,
        source_maps: &[(BundleInfo, SourceMap)],
        bundles: &[BundleInfo],
        result: &mut PipelineResult,
    ) -> Result<Vec<ExtractedFile>, Error> {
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

        Ok(extraction_result.files)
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

    /// Stage 5: Generate stubs for missing modules.
    fn generate_stubs(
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
            Some(create_spinner("Generating stubs..."))
        };

        let stub_result = stubs::generate_stubs(analysis, &self.config)?;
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

    /// Stage 6: Generate config files.
    fn generate_configs(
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
    }

    Ok(())
}
