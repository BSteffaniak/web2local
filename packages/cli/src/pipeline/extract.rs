//! Source file extraction stage.

use indicatif::ProgressBar;
use web2local_reconstructor::{Reconstructor, ReconstructorConfig};
use web2local_scraper::BundleInfo;
use web2local_sourcemap::{ExtractedFile, SourceMap};

use crate::config::ExtractConfig;
use crate::error::Error;

/// Result of the extraction stage.
#[derive(Debug, Clone)]
pub struct ExtractionResult {
    /// All extracted files.
    pub files: Vec<ExtractedFile>,

    /// Total number of files found.
    pub total_files: usize,

    /// Number of files written to disk.
    pub files_written: usize,

    /// Number of files skipped (unchanged).
    pub files_skipped: usize,
}

/// Extracts all files from the source maps and writes them to disk.
///
/// # Errors
///
/// Returns an error if file writing fails.
pub fn extract_all(
    source_maps: &[(BundleInfo, SourceMap)],
    _bundles: &[BundleInfo],
    config: &ExtractConfig,
    progress: Option<&ProgressBar>,
) -> Result<ExtractionResult, Error> {
    let mut all_files = Vec::new();
    let mut total_written = 0usize;
    let mut total_skipped = 0usize;

    // Only create reconstructor if not a dry run
    let mut reconstructor = if config.dry_run {
        None
    } else {
        Some(Reconstructor::new(ReconstructorConfig {
            output_dir: config.output_dir.clone(),
            skip_unchanged: true,
            generate_manifest: config.generate_manifest,
            ..Default::default()
        }))
    };

    if let Some(ref mut recon) = reconstructor {
        recon.set_source_url(config.url.clone());
    }

    for (bundle, source_map) in source_maps {
        if let Some(pb) = progress {
            let bundle_name = web2local_scraper::url_filename(&bundle.url)
                .unwrap_or_else(|| "unknown".to_string());
            pb.set_message(format!("Processing {bundle_name}"));
        }

        // Extract files from source map
        let files = source_map.extract_files();
        all_files.extend(files.clone());

        // Write files to disk (unless dry run)
        if let Some(ref mut recon) = reconstructor {
            let stats = recon.reconstruct_with_bundle(&files, Some(&bundle.url))?;
            total_written += stats.files_written;
            total_skipped += stats.files_skipped;
        }

        if let Some(pb) = progress {
            pb.inc(1);
        }
    }

    Ok(ExtractionResult {
        total_files: all_files.len(),
        files: all_files,
        files_written: total_written,
        files_skipped: total_skipped,
    })
}
