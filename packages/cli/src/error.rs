//! Unified error type for the CLI.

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

    /// Dependency analysis error.
    #[error("Dependency analysis error: {0}")]
    Dependency(#[from] web2local_dependency::Error),

    /// Manifest error.
    #[error("Manifest error: {0}")]
    Manifest(#[from] web2local_manifest::Error),

    /// Stub generation error.
    #[error("Stub generation error: {0}")]
    Stub(#[from] web2local_stub::Error),

    /// Version detection error.
    #[error("Version detection error: {0}")]
    Version(#[from] web2local_version::Error),

    /// Browser capture error.
    #[cfg(feature = "browser")]
    #[error("Browser capture error: {0}")]
    Capture(#[from] web2local_capture::Error),

    /// IO error.
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    /// URL parsing error.
    #[error("Invalid URL: {0}")]
    Url(#[from] url::ParseError),

    /// JSON serialization error.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// User cancelled the operation.
    #[error("Operation cancelled by user")]
    Cancelled,

    /// Output directory already exists.
    #[error("Output directory already exists: {0}")]
    OutputExists(String),

    /// No bundles found.
    #[error("No JavaScript or CSS bundles found on the page")]
    NoBundles,

    /// No source maps found (used internally, not as a fatal error).
    #[error("No source maps found in any bundles")]
    NoSourceMaps,
}

impl Error {
    /// Returns `true` if this error should be treated as a warning rather than fatal.
    #[must_use]
    pub const fn is_warning(&self) -> bool {
        matches!(self, Self::NoBundles)
    }
}
