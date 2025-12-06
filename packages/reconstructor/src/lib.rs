#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! File system reconstruction from extracted source maps for web2local.
//!
//! Takes extracted source files and writes them to disk with proper directory
//! structure, content hashing to skip unchanged files, and manifest generation.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use web2local_sourcemap::ExtractedFile;

/// Reconstructor errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// IO error during file operations.
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    /// JSON serialization/deserialization error.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// Path traversal attempt detected.
    #[error("Path traversal detected: {0}")]
    PathTraversal(String),

    /// Invalid file path.
    #[error("Invalid file path: {0}")]
    InvalidPath(String),
}

/// Statistics about a reconstruction operation.
#[derive(Debug, Clone, Default)]
pub struct ReconstructionStats {
    /// Number of files written.
    pub files_written: usize,
    /// Number of files skipped (unchanged).
    pub files_skipped: usize,
    /// Number of directories created.
    pub directories_created: usize,
    /// Total bytes written.
    pub bytes_written: u64,
}

/// Manifest entry for a reconstructed file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestEntry {
    /// The output path relative to the output directory.
    pub path: String,
    /// The original path from the source map.
    pub original_path: String,
    /// SHA256 hash of the file content.
    pub content_hash: String,
    /// Size in bytes.
    pub size: u64,
    /// When this file was extracted.
    pub extracted_at: SystemTime,
    /// Source bundle URL this file came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_bundle: Option<String>,
}

/// The reconstruction manifest file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    /// Version of the manifest format.
    pub version: u32,
    /// When the reconstruction was performed.
    pub created_at: SystemTime,
    /// The source URL that was scraped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    /// Map of output paths to manifest entries.
    pub files: BTreeMap<String, ManifestEntry>,
}

impl Default for Manifest {
    fn default() -> Self {
        Self {
            version: 1,
            created_at: switchy::time::now(),
            source_url: None,
            files: BTreeMap::new(),
        }
    }
}

impl Manifest {
    /// Creates a new manifest.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a new manifest with a source URL.
    #[must_use]
    pub fn with_source_url(source_url: String) -> Self {
        Self {
            source_url: Some(source_url),
            ..Self::default()
        }
    }

    /// Adds an entry to the manifest.
    pub fn add_entry(&mut self, entry: ManifestEntry) {
        self.files.insert(entry.path.clone(), entry);
    }

    /// Returns the number of files in the manifest.
    #[must_use]
    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    /// Loads a manifest from a file.
    ///
    /// # Errors
    ///
    /// * If the file cannot be read
    /// * If JSON parsing fails
    pub fn load(path: &Path) -> Result<Self, Error> {
        let content = switchy::fs::sync::read_to_string(path)?;
        let manifest: Self = serde_json::from_str(&content)?;
        Ok(manifest)
    }

    /// Saves the manifest to a file.
    ///
    /// # Errors
    ///
    /// * If the file cannot be written
    /// * If JSON serialization fails
    pub fn save(&self, path: &Path) -> Result<(), Error> {
        let content = serde_json::to_string_pretty(self)?;
        if let Some(parent) = path.parent() {
            switchy::fs::sync::create_dir_all(parent)?;
        }
        switchy::fs::sync::write(path, content)?;
        Ok(())
    }

    /// Gets an entry by path.
    #[must_use]
    pub fn get_entry(&self, path: &str) -> Option<&ManifestEntry> {
        self.files.get(path)
    }
}

/// Configuration for the reconstructor.
#[derive(Debug, Clone)]
pub struct ReconstructorConfig {
    /// Output directory for reconstructed files.
    pub output_dir: PathBuf,
    /// Whether to skip files that haven't changed (based on content hash).
    pub skip_unchanged: bool,
    /// Whether to generate a manifest file.
    pub generate_manifest: bool,
    /// Path to the manifest file (relative to `output_dir`).
    pub manifest_path: PathBuf,
}

impl Default for ReconstructorConfig {
    fn default() -> Self {
        Self {
            output_dir: PathBuf::from("output"),
            skip_unchanged: true,
            generate_manifest: true,
            manifest_path: PathBuf::from(".web2local-manifest.json"),
        }
    }
}

/// Reconstructs source files to disk.
pub struct Reconstructor {
    config: ReconstructorConfig,
    manifest: Manifest,
    stats: ReconstructionStats,
}

impl Reconstructor {
    /// Creates a new reconstructor with the given configuration.
    #[must_use]
    pub fn new(config: ReconstructorConfig) -> Self {
        Self {
            config,
            manifest: Manifest::new(),
            stats: ReconstructionStats::default(),
        }
    }

    /// Creates a new reconstructor with default configuration.
    #[must_use]
    pub fn with_output_dir(output_dir: PathBuf) -> Self {
        Self::new(ReconstructorConfig {
            output_dir,
            ..Default::default()
        })
    }

    /// Sets the source URL for the manifest.
    pub fn set_source_url(&mut self, url: String) {
        self.manifest.source_url = Some(url);
    }

    /// Reconstructs a list of extracted files to disk.
    ///
    /// # Errors
    ///
    /// * If file writing fails
    /// * If path validation fails
    pub fn reconstruct(&mut self, files: &[ExtractedFile]) -> Result<ReconstructionStats, Error> {
        self.reconstruct_with_bundle(files, None)
    }

    /// Reconstructs files with a source bundle reference.
    ///
    /// # Errors
    ///
    /// * If file writing fails
    /// * If path validation fails
    pub fn reconstruct_with_bundle(
        &mut self,
        files: &[ExtractedFile],
        source_bundle: Option<&str>,
    ) -> Result<ReconstructionStats, Error> {
        // Load existing manifest if it exists
        let manifest_path = self.config.output_dir.join(&self.config.manifest_path);
        if manifest_path.exists()
            && let Ok(existing) = Manifest::load(&manifest_path)
        {
            self.manifest = existing;
        }

        for file in files {
            self.write_file(file, source_bundle)?;
        }

        // Save manifest
        if self.config.generate_manifest {
            self.manifest.save(&manifest_path)?;
        }

        Ok(self.stats.clone())
    }

    /// Writes a single file to disk.
    fn write_file(
        &mut self,
        file: &ExtractedFile,
        source_bundle: Option<&str>,
    ) -> Result<(), Error> {
        // Validate and sanitize the path
        let relative_path = sanitize_path(&file.path)?;
        let output_path = self.config.output_dir.join(&relative_path);

        // Compute content hash
        let content_hash = compute_hash(&file.content);

        // Check if file already exists with same content
        if self.config.skip_unchanged {
            let path_str = relative_path.to_string_lossy().to_string();
            if let Some(existing) = self.manifest.get_entry(&path_str)
                && existing.content_hash == content_hash
            {
                self.stats.files_skipped += 1;
                return Ok(());
            }
        }

        // Create parent directories
        if let Some(parent) = output_path.parent()
            && !parent.exists()
        {
            switchy::fs::sync::create_dir_all(parent)?;
            self.stats.directories_created += 1;
        }

        // Write file
        switchy::fs::sync::write(&output_path, &file.content)?;

        let size = file.content.len() as u64;
        self.stats.files_written += 1;
        self.stats.bytes_written += size;

        // Add to manifest
        let entry = ManifestEntry {
            path: relative_path.to_string_lossy().to_string(),
            original_path: file.original_path.clone(),
            content_hash,
            size,
            extracted_at: switchy::time::now(),
            source_bundle: source_bundle.map(String::from),
        };
        self.manifest.add_entry(entry);

        Ok(())
    }

    /// Returns the current reconstruction statistics.
    #[must_use]
    pub const fn stats(&self) -> &ReconstructionStats {
        &self.stats
    }

    /// Returns the manifest.
    #[must_use]
    pub const fn manifest(&self) -> &Manifest {
        &self.manifest
    }
}

/// Sanitizes a path to prevent directory traversal attacks.
///
/// # Errors
///
/// * If the path contains `..` components that would escape the output directory
/// * If the path is empty
fn sanitize_path(path: &Path) -> Result<PathBuf, Error> {
    let mut result = PathBuf::new();
    let mut depth: i32 = 0;

    for component in path.components() {
        match component {
            std::path::Component::Normal(s) => {
                result.push(s);
                depth += 1;
            }
            std::path::Component::ParentDir => {
                if depth > 0 {
                    result.pop();
                    depth -= 1;
                } else {
                    return Err(Error::PathTraversal(path.display().to_string()));
                }
            }
            std::path::Component::CurDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => {
                // Skip current dir, root, and prefix - make paths relative
            }
        }
    }

    if result.as_os_str().is_empty() {
        return Err(Error::InvalidPath("empty path".to_string()));
    }

    Ok(result)
}

/// Computes a SHA256 hash of content.
fn compute_hash(content: &str) -> String {
    use std::fmt::Write;
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    let result = hasher.finalize();
    result.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Type of bundle (JavaScript or CSS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleType {
    /// JavaScript bundle.
    Script,
    /// CSS stylesheet.
    Stylesheet,
}

/// Information about a saved minified bundle.
#[derive(Debug, Clone)]
pub struct SavedBundle {
    /// Original URL of the bundle.
    pub url: String,
    /// Type of bundle.
    pub bundle_type: BundleType,
    /// Local path where the bundle was saved (relative to output dir).
    pub local_path: PathBuf,
    /// Size in bytes.
    pub size: u64,
}

/// Result of saving minified bundles.
#[derive(Debug, Clone, Default)]
pub struct SaveBundlesResult {
    /// Bundles that were saved.
    pub saved: Vec<SavedBundle>,
    /// Errors encountered while saving.
    pub errors: Vec<String>,
    /// Total bytes written.
    pub bytes_written: u64,
}

/// Saves minified bundles to the `_bundles/` directory.
///
/// Bundles are organized by their URL path structure:
/// - `https://example.com/navigation/index-xxx.js` -> `_bundles/navigation/index-xxx.js`
/// - `https://example.com/bundle.js` -> `_bundles/bundle.js`
///
/// # Arguments
///
/// * `bundles` - List of (url, `bundle_type`, content) tuples
/// * `output_dir` - Base output directory (e.g., `output/example.com`)
///
/// # Errors
///
/// Returns an error if directory creation fails critically.
pub fn save_bundles(
    bundles: &[(String, BundleType, String)],
    output_dir: &Path,
) -> Result<SaveBundlesResult, Error> {
    let mut result = SaveBundlesResult::default();
    let bundles_dir = output_dir.join("_bundles");

    for (url, bundle_type, content) in bundles {
        match save_single_bundle(url, *bundle_type, content, &bundles_dir) {
            Ok(saved) => {
                result.bytes_written += saved.size;
                result.saved.push(saved);
            }
            Err(e) => {
                result.errors.push(format!("Failed to save {url}: {e}"));
            }
        }
    }

    Ok(result)
}

/// Saves a single bundle to disk.
fn save_single_bundle(
    url: &str,
    bundle_type: BundleType,
    content: &str,
    bundles_dir: &Path,
) -> Result<SavedBundle, Error> {
    // Parse URL to extract path
    let parsed = url::Url::parse(url).map_err(|e| Error::InvalidPath(e.to_string()))?;

    // Get path parts and construct local path
    let path_parts: Vec<_> = parsed
        .path_segments()
        .map(|s| s.filter(|seg| !seg.is_empty()).collect())
        .unwrap_or_default();

    let (sub_dir, filename) = if path_parts.is_empty() {
        (PathBuf::new(), "bundle.js".to_string())
    } else {
        let filename = (*path_parts.last().unwrap()).to_string();
        let sub_path: PathBuf = path_parts[..path_parts.len() - 1].iter().collect();
        (sub_path, filename)
    };

    let local_path = if sub_dir.as_os_str().is_empty() {
        bundles_dir.join(&filename)
    } else {
        bundles_dir.join(&sub_dir).join(&filename)
    };

    // Check if file already exists with same content
    if local_path.exists()
        && let Ok(existing) = switchy::fs::sync::read_to_string(&local_path)
        && compute_hash(&existing) == compute_hash(content)
    {
        // File unchanged, still report as saved
        let relative_path = local_path
            .strip_prefix(bundles_dir.parent().unwrap_or(bundles_dir))
            .unwrap_or(&local_path)
            .to_path_buf();
        return Ok(SavedBundle {
            url: url.to_string(),
            bundle_type,
            local_path: relative_path,
            size: content.len() as u64,
        });
    }

    // Create parent directories
    if let Some(parent) = local_path.parent() {
        switchy::fs::sync::create_dir_all(parent)?;
    }

    // Write the file
    switchy::fs::sync::write(&local_path, content)?;

    // Return relative path from output_dir
    let relative_path = local_path
        .strip_prefix(bundles_dir.parent().unwrap_or(bundles_dir))
        .unwrap_or(&local_path)
        .to_path_buf();

    Ok(SavedBundle {
        url: url.to_string(),
        bundle_type,
        local_path: relative_path,
        size: content.len() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_path_normal() {
        assert_eq!(
            sanitize_path(Path::new("src/index.ts")).unwrap(),
            PathBuf::from("src/index.ts")
        );
    }

    #[test]
    fn test_sanitize_path_with_dots() {
        assert_eq!(
            sanitize_path(Path::new("src/../lib/utils.ts")).unwrap(),
            PathBuf::from("lib/utils.ts")
        );
    }

    #[test]
    fn test_sanitize_path_traversal_attack() {
        assert!(sanitize_path(Path::new("../../../etc/passwd")).is_err());
        assert!(sanitize_path(Path::new("src/../../secret")).is_err());
    }

    #[test]
    fn test_sanitize_path_absolute() {
        // Absolute paths should be made relative
        assert_eq!(
            sanitize_path(Path::new("/src/index.ts")).unwrap(),
            PathBuf::from("src/index.ts")
        );
    }

    #[test]
    fn test_compute_hash() {
        let hash1 = compute_hash("hello world");
        let hash2 = compute_hash("hello world");
        let hash3 = compute_hash("different content");

        assert_eq!(hash1, hash2);
        assert_ne!(hash1, hash3);
        assert_eq!(hash1.len(), 64); // SHA256 = 32 bytes = 64 hex chars
    }

    #[test]
    fn test_manifest_new() {
        let manifest = Manifest::new();
        assert_eq!(manifest.version, 1);
        assert_eq!(manifest.file_count(), 0);
    }

    #[test]
    fn test_manifest_add_entry() {
        let mut manifest = Manifest::new();

        let entry = ManifestEntry {
            path: "src/index.ts".to_string(),
            original_path: "webpack://app/./src/index.ts".to_string(),
            content_hash: compute_hash("content"),
            size: 7,
            extracted_at: switchy::time::now(),
            source_bundle: Some("bundle.js".to_string()),
        };

        manifest.add_entry(entry);
        assert_eq!(manifest.file_count(), 1);
        assert!(manifest.get_entry("src/index.ts").is_some());
    }
}
