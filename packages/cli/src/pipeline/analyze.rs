//! Dependency analysis and version detection stage.

use std::collections::BTreeMap;

use web2local_dependency::{DependencyAnalysis, VersionInfo, analyze_dependencies as dep_analyze};
use web2local_sourcemap::ExtractedFile;
use web2local_version::VersionDetector;

/// Result of the analysis stage.
#[derive(Debug, Clone)]
pub struct AnalysisResult {
    /// Dependency analysis result.
    pub dependency_analysis: DependencyAnalysis,

    /// Dependencies with their versions.
    pub dependencies: BTreeMap<String, DependencyVersionInfo>,

    /// Whether the project uses TypeScript.
    pub uses_typescript: bool,

    /// Whether the project uses JSX.
    pub uses_jsx: bool,
}

/// Information about a dependency including detected version.
#[derive(Debug, Clone)]
pub struct DependencyVersionInfo {
    /// The detected version (if any).
    pub version: Option<String>,

    /// Confidence in the version detection (0-100).
    #[allow(dead_code)]
    pub confidence: u8,

    /// Source of the version detection.
    #[allow(dead_code)]
    pub source: String,
}

/// Analyzes extracted files for dependencies and versions.
#[must_use]
pub fn analyze_dependencies(files: &[ExtractedFile]) -> AnalysisResult {
    // Run dependency analysis
    let dependency_analysis = dep_analyze(files);

    // Create version detector
    let version_detector = VersionDetector::default();

    // Combine dependency info with version detection
    let mut dependencies = BTreeMap::new();

    for (name, info) in &dependency_analysis.external_packages {
        let version_info = detect_version_for_package(name, info, files, &version_detector);
        dependencies.insert(name.clone(), version_info);
    }

    AnalysisResult {
        uses_typescript: dependency_analysis.uses_typescript,
        uses_jsx: dependency_analysis.uses_jsx,
        dependency_analysis,
        dependencies,
    }
}

/// Detects the version for a specific package.
fn detect_version_for_package(
    name: &str,
    info: &VersionInfo,
    files: &[ExtractedFile],
    detector: &VersionDetector,
) -> DependencyVersionInfo {
    // First, check if the dependency analysis already found a version
    if let Some(ref version) = info.version {
        return DependencyVersionInfo {
            version: Some(version.clone()),
            confidence: 80,
            source: format!("{:?}", info.source),
        };
    }

    // Try to detect version from source map paths
    let paths: Vec<&str> = files
        .iter()
        .filter(|f| {
            let path_str = f.path.to_string_lossy();
            path_str.contains(name) || f.original_path.contains(name)
        })
        .map(|f| f.original_path.as_str())
        .collect();

    if let Some(detected) = detector.detect_best_version(&paths) {
        return DependencyVersionInfo {
            version: Some(detected.version),
            confidence: detected.confidence,
            source: format!("{:?}", detected.source),
        };
    }

    // Try to detect from file contents (banners)
    for file in files {
        let path_str = file.path.to_string_lossy();
        if path_str.contains(name) || file.original_path.contains(name) {
            let versions = detector.detect_from_content(&file.content);
            if let Some(best) = versions.into_iter().max_by_key(|v| v.confidence) {
                return DependencyVersionInfo {
                    version: Some(best.version),
                    confidence: best.confidence,
                    source: format!("{:?}", best.source),
                };
            }
        }
    }

    // No version detected
    DependencyVersionInfo {
        version: None,
        confidence: 0,
        source: "Unknown".to_string(),
    }
}
