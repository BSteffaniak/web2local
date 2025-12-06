#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! NPM package version detection for web2local.
//!
//! Detects package versions from various sources:
//! - Source map paths (e.g., `node_modules/react@18.2.0/`)
//! - Banner/license comments in minified code
//! - VERSION constants in source code
//! - Lockfile paths embedded in source maps

use std::collections::BTreeMap;

use regex::Regex;
use semver::Version;

/// Version detection errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Invalid semver version string.
    #[error("Invalid version: {0}")]
    InvalidVersion(String),

    /// Regex compilation error.
    #[error("Regex error: {0}")]
    Regex(#[from] regex::Error),
}

/// Source of a detected version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VersionSource {
    /// Detected from source map path (e.g., `node_modules/pkg@1.0.0/`).
    SourceMapPath,
    /// Detected from lockfile path in source map.
    LockfilePath,
    /// Detected from banner/license comment.
    Banner,
    /// Detected from VERSION constant in source.
    VersionConstant,
    /// Detected via content fingerprinting against npm registry.
    Fingerprint,
    /// Inferred from peer dependency requirements.
    PeerDependency,
    /// Fallback to latest version from npm.
    NpmLatest,
}

impl VersionSource {
    /// Returns the confidence level of this source (higher is more reliable).
    #[must_use]
    pub const fn confidence(&self) -> u8 {
        match self {
            Self::LockfilePath => 100,
            Self::SourceMapPath => 95,
            Self::VersionConstant => 90,
            Self::Banner => 80,
            Self::Fingerprint => 70,
            Self::PeerDependency => 50,
            Self::NpmLatest => 10,
        }
    }
}

/// A detected version with its source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedVersion {
    /// The detected version string.
    pub version: String,
    /// Parsed semver version, if valid.
    pub semver: Option<Version>,
    /// Where this version was detected from.
    pub source: VersionSource,
    /// Confidence score (0-100).
    pub confidence: u8,
}

impl DetectedVersion {
    /// Creates a new detected version.
    #[must_use]
    pub fn new(version: impl Into<String>, source: VersionSource) -> Self {
        let version = version.into();
        let semver = Version::parse(&version).ok();
        let confidence = source.confidence();
        Self {
            version,
            semver,
            source,
            confidence,
        }
    }

    /// Returns true if this is a valid semver version.
    #[must_use]
    pub const fn is_valid_semver(&self) -> bool {
        self.semver.is_some()
    }
}

/// Version detector that extracts versions from various sources.
#[derive(Debug)]
#[allow(clippy::struct_field_names)]
pub struct VersionDetector {
    /// Regex for version in path (e.g., `package@1.2.3` or `package/1.2.3/`).
    path_version_regex: Regex,
    /// Regex for version in banner comments.
    banner_version_regex: Regex,
    /// Regex for VERSION constant.
    constant_version_regex: Regex,
    /// Regex for lockfile path versions.
    lockfile_version_regex: Regex,
}

impl Default for VersionDetector {
    fn default() -> Self {
        Self::new().expect("Default regexes should compile")
    }
}

impl VersionDetector {
    /// Creates a new version detector.
    ///
    /// # Errors
    ///
    /// Returns an error if regex compilation fails.
    pub fn new() -> Result<Self, Error> {
        Ok(Self {
            // Matches: package@1.2.3, package/1.2.3/, @scope/package@1.2.3
            path_version_regex: Regex::new(
                r"(?:^|/)(?:@[\w.-]+/)?[\w.-]+[@/](v?\d+\.\d+\.\d+(?:-[\w.]+)?(?:\+[\w.]+)?)",
            )?,
            // Matches: v1.2.3, version 1.2.3, Version: 1.2.3, @version 1.2.3
            banner_version_regex: Regex::new(
                r"(?i)(?:@version\s+|version[:\s]+|v)(\d+\.\d+\.\d+(?:-[\w.]+)?(?:\+[\w.]+)?)",
            )?,
            // Matches: VERSION = "1.2.3", version: '1.2.3', __VERSION__ = `1.2.3`
            constant_version_regex: Regex::new(
                r#"(?:VERSION|version|__VERSION__|__version__)\s*[:=]\s*["'`](\d+\.\d+\.\d+(?:-[\w.]+)?(?:\+[\w.]+)?)["'`]"#,
            )?,
            // Matches: node_modules/.pnpm/package@1.2.3/, .yarn/cache/package-npm-1.2.3-hash
            // For yarn cache, the pattern is: package-npm-VERSION-HASH/
            lockfile_version_regex: Regex::new(
                r"(?:\.pnpm/(?:@[\w.-]+\+)?[\w.-]+@|\.yarn/cache/[\w.-]+-npm-|\.npm/[\w.-]+-)(\d+\.\d+\.\d+)",
            )?,
        })
    }

    /// Detects version from a source map path.
    #[must_use]
    pub fn detect_from_path(&self, path: &str) -> Option<DetectedVersion> {
        // First try lockfile-style paths (highest confidence)
        if let Some(caps) = self.lockfile_version_regex.captures(path)
            && let Some(version) = caps.get(1)
        {
            return Some(DetectedVersion::new(
                version.as_str(),
                VersionSource::LockfilePath,
            ));
        }

        // Then try regular path versions
        if let Some(caps) = self.path_version_regex.captures(path)
            && let Some(version) = caps.get(1)
        {
            let v = version.as_str();
            // Strip leading 'v' if present
            let v = v.strip_prefix('v').unwrap_or(v);
            return Some(DetectedVersion::new(v, VersionSource::SourceMapPath));
        }

        None
    }

    /// Detects version from source code content (banners and constants).
    #[must_use]
    pub fn detect_from_content(&self, content: &str) -> Vec<DetectedVersion> {
        let mut versions = Vec::new();

        // Check for VERSION constants first (more specific)
        for caps in self.constant_version_regex.captures_iter(content) {
            if let Some(version) = caps.get(1) {
                versions.push(DetectedVersion::new(
                    version.as_str(),
                    VersionSource::VersionConstant,
                ));
            }
        }

        // Then check banner comments (first 2000 chars only for performance)
        // Use is_char_boundary to avoid panicking on multi-byte UTF-8 characters
        let banner_region = if content.len() > 2000 {
            let mut end = 2000;
            while end > 0 && !content.is_char_boundary(end) {
                end -= 1;
            }
            &content[..end]
        } else {
            content
        };

        for caps in self.banner_version_regex.captures_iter(banner_region) {
            if let Some(version) = caps.get(1) {
                let v = version.as_str();
                // Avoid duplicates
                if !versions.iter().any(|dv| dv.version == v) {
                    versions.push(DetectedVersion::new(v, VersionSource::Banner));
                }
            }
        }

        versions
    }

    /// Detects versions from multiple source map paths for a package.
    ///
    /// Returns the best version based on confidence and frequency.
    #[must_use]
    pub fn detect_best_version(&self, paths: &[&str]) -> Option<DetectedVersion> {
        let mut version_counts: BTreeMap<String, (DetectedVersion, usize)> = BTreeMap::new();

        for path in paths {
            if let Some(detected) = self.detect_from_path(path) {
                version_counts
                    .entry(detected.version.clone())
                    .and_modify(|(_, count)| *count += 1)
                    .or_insert((detected, 1));
            }
        }

        // Find the version with highest (confidence * count) score
        version_counts
            .into_values()
            .max_by_key(|(dv, count)| {
                u32::from(dv.confidence) * u32::try_from(*count).unwrap_or(u32::MAX)
            })
            .map(|(dv, _)| dv)
    }
}

/// Extracts package name from a path.
///
/// Handles scoped packages (`@scope/package`) and regular packages.
#[must_use]
pub fn extract_package_name(path: &str) -> Option<String> {
    // Look for node_modules pattern
    let nm_idx = path.find("node_modules/")?;
    let after_nm = &path[nm_idx + 13..];

    // Handle scoped packages
    if after_nm.starts_with('@') {
        let parts: Vec<&str> = after_nm.splitn(3, '/').collect();
        if parts.len() >= 2 {
            // Check if there's a version suffix
            let pkg_part = parts[1];
            let pkg_name = pkg_part
                .find('@')
                .map_or(pkg_part, |at_idx| &pkg_part[..at_idx]);
            return Some(format!("{}/{}", parts[0], pkg_name));
        }
    } else {
        // Regular package
        let parts: Vec<&str> = after_nm.splitn(2, '/').collect();
        if !parts.is_empty() {
            let pkg_part = parts[0];
            // Check if there's a version suffix
            let pkg_name = pkg_part
                .find('@')
                .map_or(pkg_part, |at_idx| &pkg_part[..at_idx]);
            return Some(pkg_name.to_string());
        }
    }

    None
}

/// Common version patterns found in popular packages.
pub mod patterns {
    /// Known banner patterns for popular packages.
    pub const REACT_BANNER: &str = "React v";
    pub const VUE_BANNER: &str = "Vue.js v";
    pub const LODASH_BANNER: &str = "lodash";
    pub const JQUERY_BANNER: &str = "jQuery v";

    /// Extracts React version from banner.
    #[must_use]
    pub fn extract_react_version(content: &str) -> Option<&str> {
        let idx = content.find(REACT_BANNER)?;
        let start = idx + REACT_BANNER.len();
        let rest = &content[start..];
        let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.')?;
        Some(&rest[..end])
    }

    /// Extracts Vue version from banner.
    #[must_use]
    pub fn extract_vue_version(content: &str) -> Option<&str> {
        let idx = content.find(VUE_BANNER)?;
        let start = idx + VUE_BANNER.len();
        let rest = &content[start..];
        let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.')?;
        Some(&rest[..end])
    }
}

/// Validates and normalizes a version string.
///
/// # Errors
///
/// Returns an error if the version is not valid semver.
pub fn validate_version(version: &str) -> Result<Version, Error> {
    // Strip leading 'v' if present
    let version = version.strip_prefix('v').unwrap_or(version);
    Version::parse(version).map_err(|_| Error::InvalidVersion(version.to_string()))
}

/// Compares two versions and returns the newer one.
#[must_use]
pub fn newer_version<'a>(a: &'a str, b: &'a str) -> Option<&'a str> {
    let va = Version::parse(a.strip_prefix('v').unwrap_or(a)).ok()?;
    let vb = Version::parse(b.strip_prefix('v').unwrap_or(b)).ok()?;

    if va > vb { Some(a) } else { Some(b) }
}

/// Checks if a version satisfies a semver range.
///
/// Supports basic ranges: `^1.2.3`, `~1.2.3`, `>=1.2.3`, `1.2.x`, `*`.
#[must_use]
pub fn satisfies_range(version: &str, range: &str) -> bool {
    let Ok(version) = Version::parse(version.strip_prefix('v').unwrap_or(version)) else {
        return false;
    };

    let range = range.trim();

    // Handle wildcards
    if range == "*" || range == "latest" {
        return true;
    }

    // Handle x ranges (1.2.x, 1.x, 1.x.x)
    if range.contains('x') || range.contains('X') {
        let parts: Vec<&str> = range.split('.').collect();
        if !parts.is_empty()
            && let Ok(major) = parts[0].parse::<u64>()
            && version.major != major
        {
            return false;
        }
        if parts.len() > 1
            && !parts[1].eq_ignore_ascii_case("x")
            && let Ok(minor) = parts[1].parse::<u64>()
            && version.minor != minor
        {
            return false;
        }
        return true;
    }

    // Handle caret ranges (^1.2.3)
    if let Some(rest) = range.strip_prefix('^')
        && let Ok(min) = Version::parse(rest)
    {
        // ^1.2.3 means >=1.2.3 and <2.0.0 (for major > 0)
        // ^0.2.3 means >=0.2.3 and <0.3.0 (for major = 0, minor > 0)
        // ^0.0.3 means >=0.0.3 and <0.0.4 (for major = 0, minor = 0)
        if version < min {
            return false;
        }
        if min.major > 0 {
            return version.major == min.major;
        } else if min.minor > 0 {
            return version.major == 0 && version.minor == min.minor;
        }
        return version.major == 0 && version.minor == 0 && version.patch == min.patch;
    }

    // Handle tilde ranges (~1.2.3)
    if let Some(rest) = range.strip_prefix('~')
        && let Ok(min) = Version::parse(rest)
    {
        // ~1.2.3 means >=1.2.3 and <1.3.0
        if version < min {
            return false;
        }
        return version.major == min.major && version.minor == min.minor;
    }

    // Handle comparison operators
    if let Some(rest) = range.strip_prefix(">=")
        && let Ok(min) = Version::parse(rest.trim())
    {
        return version >= min;
    }
    if let Some(rest) = range.strip_prefix("<=")
        && let Ok(max) = Version::parse(rest.trim())
    {
        return version <= max;
    }
    if let Some(rest) = range.strip_prefix('>')
        && let Ok(min) = Version::parse(rest.trim())
    {
        return version > min;
    }
    if let Some(rest) = range.strip_prefix('<')
        && let Ok(max) = Version::parse(rest.trim())
    {
        return version < max;
    }
    if let Some(rest) = range.strip_prefix('=')
        && let Ok(exact) = Version::parse(rest.trim())
    {
        return version == exact;
    }

    // Exact match
    if let Ok(exact) = Version::parse(range) {
        return version == exact;
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_from_path_simple() {
        let detector = VersionDetector::default();

        let result = detector.detect_from_path("node_modules/react@18.2.0/index.js");
        assert!(result.is_some());
        let v = result.unwrap();
        assert_eq!(v.version, "18.2.0");
        assert_eq!(v.source, VersionSource::SourceMapPath);
    }

    #[test]
    fn test_detect_from_path_scoped() {
        let detector = VersionDetector::default();

        let result = detector.detect_from_path("node_modules/@babel/core@7.23.0/lib/index.js");
        assert!(result.is_some());
        assert_eq!(result.unwrap().version, "7.23.0");
    }

    #[test]
    fn test_detect_from_path_pnpm() {
        let detector = VersionDetector::default();

        let result = detector
            .detect_from_path("node_modules/.pnpm/react@18.2.0/node_modules/react/index.js");
        assert!(result.is_some());
        let v = result.unwrap();
        assert_eq!(v.version, "18.2.0");
        assert_eq!(v.source, VersionSource::LockfilePath);
    }

    #[test]
    fn test_detect_from_path_yarn() {
        let detector = VersionDetector::default();

        let result = detector.detect_from_path(".yarn/cache/lodash-npm-4.17.21-xyz/index.js");
        assert!(result.is_some());
        assert_eq!(result.unwrap().version, "4.17.21");
    }

    #[test]
    fn test_detect_from_content_banner() {
        let detector = VersionDetector::default();

        let content = "/*! React v18.2.0 | MIT License */\nvar React = ...";
        let versions = detector.detect_from_content(content);
        assert!(!versions.is_empty());
        assert_eq!(versions[0].version, "18.2.0");
    }

    #[test]
    fn test_detect_from_content_constant() {
        let detector = VersionDetector::default();

        let content = r#"const VERSION = "2.5.0"; export default { version: VERSION };"#;
        let versions = detector.detect_from_content(content);
        assert!(!versions.is_empty());
        assert_eq!(versions[0].version, "2.5.0");
        assert_eq!(versions[0].source, VersionSource::VersionConstant);
    }

    #[test]
    fn test_extract_package_name() {
        assert_eq!(
            extract_package_name("node_modules/react/index.js"),
            Some("react".to_string())
        );
        assert_eq!(
            extract_package_name("node_modules/@babel/core/lib/index.js"),
            Some("@babel/core".to_string())
        );
        assert_eq!(
            extract_package_name("node_modules/lodash@4.17.21/lodash.js"),
            Some("lodash".to_string())
        );
    }

    #[test]
    fn test_validate_version() {
        assert!(validate_version("1.2.3").is_ok());
        assert!(validate_version("v1.2.3").is_ok());
        assert!(validate_version("1.2.3-beta.1").is_ok());
        assert!(validate_version("invalid").is_err());
    }

    #[test]
    fn test_newer_version() {
        assert_eq!(newer_version("1.2.3", "1.2.4"), Some("1.2.4"));
        assert_eq!(newer_version("2.0.0", "1.9.9"), Some("2.0.0"));
        assert_eq!(newer_version("1.0.0", "1.0.0"), Some("1.0.0"));
    }

    #[test]
    fn test_satisfies_range_caret() {
        assert!(satisfies_range("1.2.3", "^1.0.0"));
        assert!(satisfies_range("1.9.9", "^1.0.0"));
        assert!(!satisfies_range("2.0.0", "^1.0.0"));
        assert!(!satisfies_range("0.9.9", "^1.0.0"));
    }

    #[test]
    fn test_satisfies_range_tilde() {
        assert!(satisfies_range("1.2.3", "~1.2.0"));
        assert!(satisfies_range("1.2.9", "~1.2.0"));
        assert!(!satisfies_range("1.3.0", "~1.2.0"));
    }

    #[test]
    fn test_satisfies_range_comparison() {
        assert!(satisfies_range("1.5.0", ">=1.0.0"));
        assert!(!satisfies_range("0.9.0", ">=1.0.0"));
        assert!(satisfies_range("1.0.0", ">0.9.0"));
        assert!(satisfies_range("1.0.0", "<2.0.0"));
    }

    #[test]
    fn test_satisfies_range_wildcard() {
        assert!(satisfies_range("1.2.3", "*"));
        assert!(satisfies_range("99.99.99", "*"));
        assert!(satisfies_range("1.2.3", "1.x"));
        assert!(satisfies_range("1.9.9", "1.x"));
        assert!(!satisfies_range("2.0.0", "1.x"));
    }

    #[test]
    fn test_version_confidence() {
        assert!(
            VersionSource::LockfilePath.confidence() > VersionSource::SourceMapPath.confidence()
        );
        assert!(VersionSource::SourceMapPath.confidence() > VersionSource::Banner.confidence());
        assert!(VersionSource::Banner.confidence() > VersionSource::NpmLatest.confidence());
    }
}
