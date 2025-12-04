#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! CLI tool for extracting source code from JavaScript source maps.

use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use colored::Colorize;
use indicatif::{ProgressBar, ProgressStyle};
use web2local_http::HttpClient;
use web2local_reconstructor::{Reconstructor, ReconstructorConfig};
use web2local_scraper::Scraper;

/// CLI errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// HTTP error.
    #[error("HTTP error: {0}")]
    Http(#[from] web2local_http::Error),

    /// Scraper error.
    #[error("Scraper error: {0}")]
    Scraper(#[from] web2local_scraper::Error),

    /// Source map error.
    #[error("Source map error: {0}")]
    SourceMap(#[from] web2local_sourcemap::Error),

    /// Reconstructor error.
    #[error("Reconstructor error: {0}")]
    Reconstructor(#[from] web2local_reconstructor::Error),

    /// IO error.
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    /// URL parsing error.
    #[error("Invalid URL: {0}")]
    Url(#[from] url::ParseError),
}

/// `Web2Local` - Extract source code from JavaScript source maps
#[derive(Parser)]
#[command(name = "web2local")]
#[command(author, version, about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Extract source files from a URL's source maps
    Extract {
        /// The URL to extract source maps from
        url: String,

        /// Output directory for extracted files
        #[arg(short, long, default_value = "output")]
        output: PathBuf,

        /// Skip unchanged files (based on content hash)
        #[arg(long, default_value = "true")]
        skip_unchanged: bool,

        /// Verbose output
        #[arg(short, long)]
        verbose: bool,
    },
}

#[switchy::unsync::main]
async fn main() -> Result<(), Error> {
    web2local_logging::init();

    let cli = Cli::parse();

    match cli.command {
        Commands::Extract {
            url,
            output,
            skip_unchanged,
            verbose,
        } => {
            extract_command(&url, &output, skip_unchanged, verbose).await?;
        }
    }

    Ok(())
}

async fn extract_command(
    url: &str,
    output: &Path,
    skip_unchanged: bool,
    verbose: bool,
) -> Result<(), Error> {
    println!(
        "{} Extracting source maps from {}",
        "→".cyan(),
        url.bright_blue()
    );

    // Parse URL to extract hostname for output directory
    let parsed_url = url::Url::parse(url)?;
    let hostname = parsed_url.host_str().unwrap_or("unknown");
    let site_output = output.join(hostname);

    // Create HTTP client with caching (cache is shared across all sites)
    let cache_dir = output.join(".cache");
    let client = HttpClient::with_cache(cache_dir);
    let scraper = Scraper::new(client);

    // Scrape the page for bundles
    let spinner = create_spinner("Discovering bundles...");
    let bundles = scraper.scrape_page(url).await?;
    spinner.finish_with_message(format!("Found {} bundles", bundles.len()));

    if bundles.is_empty() {
        println!(
            "{} No JavaScript or CSS bundles found on the page",
            "⚠".yellow()
        );
        return Ok(());
    }

    // Filter bundles with source maps
    let bundles_with_maps: Vec<_> = bundles
        .iter()
        .filter(|b| b.source_map_url.is_some() || b.source_map.is_some())
        .collect();

    if bundles_with_maps.is_empty() {
        println!("{} No source maps found in any bundles", "⚠".yellow());
        return Ok(());
    }

    println!(
        "{} Found {} bundles with source maps",
        "✓".green(),
        bundles_with_maps.len()
    );

    // Create reconstructor with site-specific output directory
    let mut reconstructor = Reconstructor::new(ReconstructorConfig {
        output_dir: site_output.clone(),
        skip_unchanged,
        generate_manifest: true,
        ..Default::default()
    });
    reconstructor.set_source_url(url.to_string());

    // Process each bundle
    let progress = create_progress_bar(bundles_with_maps.len() as u64, "Processing bundles");

    let mut total_files = 0usize;
    let mut total_written = 0usize;
    let mut total_skipped = 0usize;

    for bundle in bundles_with_maps {
        let bundle_name =
            web2local_scraper::url_filename(&bundle.url).unwrap_or_else(|| "unknown".to_string());

        progress.set_message(format!("Processing {bundle_name}"));

        // Get the source map
        let source_map = if let Some(ref map) = bundle.source_map {
            map.clone()
        } else if let Some(ref map_url) = bundle.source_map_url {
            scraper.fetch_source_map(map_url).await?
        } else {
            continue;
        };

        if verbose {
            println!(
                "  {} {} sources in {}",
                "→".cyan(),
                source_map.source_count(),
                bundle_name
            );
        }

        // Extract files from source map
        let files = source_map.extract_files();
        total_files += files.len();

        // Reconstruct files
        let stats = reconstructor.reconstruct_with_bundle(&files, Some(&bundle.url))?;
        total_written += stats.files_written;
        total_skipped += stats.files_skipped;

        progress.inc(1);
    }

    progress.finish_and_clear();

    // Print summary
    println!();
    println!("{}", "Extraction complete!".green().bold());
    println!("  {} Total source files found: {}", "•".cyan(), total_files);
    println!(
        "  {} Files written: {}",
        "•".cyan(),
        total_written.to_string().green()
    );
    if total_skipped > 0 {
        println!(
            "  {} Files skipped (unchanged): {}",
            "•".cyan(),
            total_skipped.to_string().yellow()
        );
    }
    println!(
        "  {} Output directory: {}",
        "•".cyan(),
        site_output.display().to_string().bright_blue()
    );

    Ok(())
}

fn create_spinner(message: &str) -> ProgressBar {
    let spinner = ProgressBar::new_spinner();
    spinner.set_style(
        ProgressStyle::default_spinner()
            .template("{spinner:.cyan} {msg}")
            .expect("valid template"),
    );
    spinner.set_message(message.to_string());
    spinner.enable_steady_tick(std::time::Duration::from_millis(100));
    spinner
}

fn create_progress_bar(len: u64, message: &str) -> ProgressBar {
    let bar = ProgressBar::new(len);
    bar.set_style(
        ProgressStyle::default_bar()
            .template("{spinner:.cyan} [{bar:40.cyan/blue}] {pos}/{len} {msg}")
            .expect("valid template")
            .progress_chars("█▓░"),
    );
    bar.set_message(message.to_string());
    bar
}
