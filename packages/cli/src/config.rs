//! CLI configuration and argument parsing.

use std::path::PathBuf;
use std::time::Duration;

use clap::{Parser, Subcommand};

/// `Web2Local` - Extract source code from JavaScript source maps.
#[derive(Parser)]
#[command(name = "web2local")]
#[command(author, version, about, long_about = None)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

/// Available commands.
#[derive(Subcommand)]
pub enum Commands {
    /// Extract source files from a URL's source maps
    Extract(ExtractArgs),
}

/// Arguments for the extract command.
#[derive(Parser, Clone)]
#[allow(clippy::struct_excessive_bools)]
pub struct ExtractArgs {
    /// The URL to extract source maps from
    pub url: String,

    /// Output directory for extracted files.
    ///
    /// If not specified, files are written to `./output/<hostname>/`.
    /// If specified, files are written directly to the given directory.
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Verbose output
    #[arg(short, long)]
    pub verbose: bool,

    /// Output as JSON (machine-readable format)
    #[arg(long)]
    pub json: bool,

    /// Preview extraction without writing files
    #[arg(long)]
    pub dry_run: bool,

    /// Overwrite existing output directory without prompting
    #[arg(long)]
    pub overwrite: bool,

    /// Skip dependency analysis
    #[arg(long)]
    pub no_analyze: bool,

    /// Skip stub generation for missing modules
    #[arg(long)]
    pub no_stubs: bool,

    /// Skip config file generation (package.json, tsconfig.json, etc.)
    #[arg(long)]
    pub no_configs: bool,

    /// Skip manifest generation
    #[arg(long)]
    pub no_manifest: bool,

    /// Use headless browser for JavaScript-rendered pages
    #[cfg(feature = "browser")]
    #[arg(long)]
    pub browser: bool,

    /// Wait time in seconds after page load (browser mode only)
    #[cfg(feature = "browser")]
    #[arg(long, default_value = "2")]
    pub wait: u64,

    /// Block images and fonts in browser mode
    #[cfg(feature = "browser")]
    #[arg(long)]
    pub block_media: bool,

    /// Timeout in seconds for HTTP requests and page loads
    #[arg(long, default_value = "60")]
    pub timeout: u64,

    /// Additionally save minified bundles that have source maps.
    ///
    /// By default, only bundles WITHOUT source maps are saved to `_bundles/`.
    /// With this flag, ALL bundles are saved (useful for debugging or archival).
    #[arg(long)]
    pub save_bundles: bool,

    /// Skip static asset capture (HTML, images, fonts, etc.)
    #[cfg(feature = "browser")]
    #[arg(long)]
    pub no_static: bool,

    /// Skip image capture
    #[cfg(feature = "browser")]
    #[arg(long)]
    pub no_images: bool,

    /// Skip font capture
    #[cfg(feature = "browser")]
    #[arg(long)]
    pub no_fonts: bool,

    /// Capture media files (video/audio) - disabled by default due to size
    #[cfg(feature = "browser")]
    #[arg(long)]
    pub capture_media: bool,

    /// Skip external/cross-origin asset capture
    #[cfg(feature = "browser")]
    #[arg(long)]
    pub no_external: bool,

    /// Maximum asset size in bytes (default: 50MB)
    #[cfg(feature = "browser")]
    #[arg(long, default_value = "52428800")]
    pub max_asset_size: usize,
}

/// Resolved configuration after processing CLI arguments.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)]
pub struct ExtractConfig {
    /// Source URL to extract from.
    pub url: String,

    /// Hostname extracted from the URL.
    pub hostname: String,

    /// Output directory (resolved from args).
    pub output_dir: PathBuf,

    /// Directory for HTTP cache.
    pub cache_dir: PathBuf,

    /// Whether verbose output is enabled.
    pub verbose: bool,

    /// Whether to output JSON.
    pub json_output: bool,

    /// Whether this is a dry run.
    pub dry_run: bool,

    /// Whether to overwrite without prompting.
    pub overwrite: bool,

    /// Whether to analyze dependencies.
    pub analyze: bool,

    /// Whether to generate stubs.
    pub generate_stubs: bool,

    /// Whether to generate config files.
    pub generate_configs: bool,

    /// Whether to generate manifest.
    pub generate_manifest: bool,

    /// Timeout for HTTP requests and page loads.
    pub timeout: Duration,

    /// Whether to save all bundles (including those with source maps).
    /// By default, only bundles without source maps are saved.
    pub save_all_bundles: bool,

    /// Whether to capture static assets.
    #[cfg(feature = "browser")]
    pub capture_static: bool,

    /// Whether to capture images.
    #[cfg(feature = "browser")]
    pub capture_images: bool,

    /// Whether to capture fonts.
    #[cfg(feature = "browser")]
    pub capture_fonts: bool,

    /// Whether to capture media (video/audio).
    #[cfg(feature = "browser")]
    pub capture_media: bool,

    /// Whether to capture external/cross-origin assets.
    #[cfg(feature = "browser")]
    pub capture_external: bool,

    /// Maximum asset size in bytes.
    #[cfg(feature = "browser")]
    pub max_asset_size: usize,

    /// Browser mode settings.
    #[cfg(feature = "browser")]
    pub browser: Option<BrowserConfig>,
}

/// Browser automation configuration.
#[cfg(feature = "browser")]
#[derive(Debug, Clone)]
pub struct BrowserConfig {
    /// Wait time after page load.
    pub wait_seconds: u64,

    /// Whether to block images and fonts.
    pub block_media: bool,
}

impl ExtractConfig {
    /// Creates a config from CLI arguments.
    ///
    /// # Errors
    ///
    /// Returns an error if the URL is invalid.
    pub fn from_args(args: &ExtractArgs) -> Result<Self, url::ParseError> {
        let parsed_url = url::Url::parse(&args.url)?;
        let hostname = parsed_url.host_str().unwrap_or("unknown").to_string();

        // Determine output directory:
        // - If -o is specified, use it directly
        // - Otherwise, use ./output/<hostname>
        let output_dir = args
            .output
            .clone()
            .unwrap_or_else(|| PathBuf::from("output").join(&hostname));

        // Cache directory is always ~/.cache/web2local
        let cache_dir = dirs::cache_dir()
            .unwrap_or_else(|| PathBuf::from(".cache"))
            .join("web2local");

        Ok(Self {
            url: args.url.clone(),
            hostname,
            output_dir,
            cache_dir,
            verbose: args.verbose,
            json_output: args.json,
            dry_run: args.dry_run,
            overwrite: args.overwrite,
            analyze: !args.no_analyze,
            generate_stubs: !args.no_stubs,
            generate_configs: !args.no_configs,
            generate_manifest: !args.no_manifest,
            timeout: Duration::from_secs(args.timeout),
            save_all_bundles: args.save_bundles,
            #[cfg(feature = "browser")]
            capture_static: !args.no_static,
            #[cfg(feature = "browser")]
            capture_images: !args.no_images,
            #[cfg(feature = "browser")]
            capture_fonts: !args.no_fonts,
            #[cfg(feature = "browser")]
            capture_media: args.capture_media,
            #[cfg(feature = "browser")]
            capture_external: !args.no_external,
            #[cfg(feature = "browser")]
            max_asset_size: args.max_asset_size,
            #[cfg(feature = "browser")]
            browser: if args.browser {
                Some(BrowserConfig {
                    wait_seconds: args.wait,
                    block_media: args.block_media,
                })
            } else {
                None
            },
        })
    }

    /// Returns `true` if browser mode is enabled.
    #[cfg(feature = "browser")]
    #[must_use]
    pub const fn use_browser(&self) -> bool {
        self.browser.is_some()
    }
}
