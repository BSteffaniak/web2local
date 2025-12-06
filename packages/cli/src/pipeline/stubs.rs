//! Stub generation stage.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use web2local_reconstructor::{BundleType, SavedBundle};
use web2local_stub::{StubConfig, StubType, generate_stub};

use crate::config::ExtractConfig;
use crate::error::Error;
use crate::pipeline::analyze::AnalysisResult;

/// Result of the module stub generation stage.
#[derive(Debug, Clone)]
pub struct StubResult {
    /// Number of stubs written.
    pub stubs_written: usize,

    /// Paths of stubs written.
    #[allow(dead_code)]
    pub stub_paths: Vec<String>,
}

/// Information about an extracted bundle (for entry point generation).
#[derive(Debug, Clone)]
pub struct ExtractedBundleInfo {
    /// Name of the bundle directory.
    pub bundle_name: String,
    /// Detected entry point path (relative to bundle dir), if any.
    pub entry_point: Option<String>,
}

/// Result of bundle stub entry point generation.
#[derive(Debug, Clone)]
pub struct BundleStubResult {
    /// Number of stubs generated.
    pub stubs_generated: usize,
    /// Path to the generated entry point.
    pub entry_point_path: PathBuf,
    /// Errors encountered.
    pub errors: Vec<String>,
}

/// Generates stubs for missing modules.
///
/// # Errors
///
/// Returns an error if writing stubs fails.
pub fn generate_module_stubs(
    analysis: &AnalysisResult,
    config: &ExtractConfig,
) -> Result<StubResult, Error> {
    let mut stubs_written = 0;
    let mut stub_paths = Vec::new();

    // Find workspace packages that might need stubs (internal imports without files)
    let workspace_packages = &analysis.dependency_analysis.workspace_packages;

    for pkg in workspace_packages {
        // Check if this package has an index file
        let index_candidates = [
            format!("{pkg}/index.ts"),
            format!("{pkg}/index.tsx"),
            format!("{pkg}/index.js"),
            format!("{pkg}/index.jsx"),
        ];

        let needs_index = !index_candidates
            .iter()
            .any(|p| config.output_dir.join(p).exists());

        if needs_index {
            // Generate an index stub
            let stub_path = config.output_dir.join(format!("{pkg}/index.ts"));

            if let Some(parent) = stub_path.parent() {
                switchy::fs::sync::create_dir_all(parent)?;
            }

            let stub_config = StubConfig::with_default_export();
            let content = generate_stub(StubType::TypeScript, &stub_config);

            switchy::fs::sync::write(&stub_path, &content)?;
            stubs_written += 1;
            stub_paths.push(format!("{pkg}/index.ts"));
        }
    }

    // Generate CSS module declarations
    let css_module_stubs = generate_css_module_stubs(&config.output_dir)?;
    stubs_written += css_module_stubs.len();
    stub_paths.extend(css_module_stubs);

    Ok(StubResult {
        stubs_written,
        stub_paths,
    })
}

/// Generates .d.ts files for CSS modules.
fn generate_css_module_stubs(output_dir: &Path) -> Result<Vec<String>, Error> {
    let mut stubs = Vec::new();

    // Find all .module.css files that don't have a .d.ts
    let css_files = find_css_modules(output_dir)?;

    for css_file in css_files {
        let dts_path = format!("{css_file}.d.ts");
        let full_dts_path = output_dir.join(&dts_path);

        if !full_dts_path.exists() {
            // Read the CSS file to extract class names
            let css_content = switchy::fs::sync::read_to_string(output_dir.join(&css_file))?;
            let classes = extract_css_classes(&css_content);

            // Generate the declaration
            let stub_config = StubConfig::default().with_css_classes(classes);
            let content = generate_stub(StubType::CssModule, &stub_config);

            if let Some(parent) = full_dts_path.parent() {
                switchy::fs::sync::create_dir_all(parent)?;
            }

            switchy::fs::sync::write(&full_dts_path, &content)?;
            stubs.push(dts_path);
        }
    }

    Ok(stubs)
}

/// Finds all CSS module files in the output directory.
fn find_css_modules(dir: &Path) -> Result<Vec<String>, Error> {
    let mut modules = Vec::new();

    if !dir.exists() {
        return Ok(modules);
    }

    find_css_modules_recursive(dir, dir, &mut modules)?;
    Ok(modules)
}

fn find_css_modules_recursive(
    base: &Path,
    current: &Path,
    modules: &mut Vec<String>,
) -> Result<(), Error> {
    for entry in std::fs::read_dir(current)? {
        let entry = entry?;
        let path = entry.path();

        if path.is_dir() {
            find_css_modules_recursive(base, &path, modules)?;
        } else if let Some(name) = path.file_name().and_then(|n| n.to_str())
            && (name.contains(".module.css") || name.contains(".module.scss"))
            && let Ok(relative) = path.strip_prefix(base)
        {
            modules.push(relative.display().to_string());
        }
    }

    Ok(())
}

/// Extracts CSS class names from CSS content.
fn extract_css_classes(content: &str) -> BTreeSet<String> {
    let mut classes = BTreeSet::new();

    // Simple regex-like extraction of class names
    // Matches .className patterns
    let mut chars = content.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '.' {
            let mut class_name = String::new();
            while let Some(&next) = chars.peek() {
                if next.is_alphanumeric() || next == '_' || next == '-' {
                    class_name.push(chars.next().unwrap());
                } else {
                    break;
                }
            }
            if !class_name.is_empty() && !class_name.starts_with(|c: char| c.is_numeric()) {
                classes.insert(class_name);
            }
        }
    }

    classes
}

/// Common entry point patterns to look for in bundle directories.
const ENTRY_POINT_PATTERNS: &[&str] = &[
    "src/index.tsx",
    "src/index.ts",
    "src/index.jsx",
    "src/index.js",
    "src/main.tsx",
    "src/main.ts",
    "index.tsx",
    "index.ts",
    "index.jsx",
    "index.js",
    "main.tsx",
    "main.ts",
];

/// Detects the entry point file in a bundle directory.
fn detect_bundle_entry_point(bundle_dir: &Path) -> Option<String> {
    for pattern in ENTRY_POINT_PATTERNS {
        let file_path = bundle_dir.join(pattern);
        if file_path.exists() {
            return Some((*pattern).to_string());
        }
    }
    None
}

/// Generates a stub entry point that imports minified bundles and re-exports
/// extracted source entry points.
///
/// This creates `src/index.ts` which:
/// - Re-exports from extracted bundle entry points
/// - Imports minified bundles from `_bundles/`
#[must_use]
pub fn generate_bundle_stubs(
    saved_bundles: &[SavedBundle],
    extracted_bundles: &[ExtractedBundleInfo],
    config: &ExtractConfig,
) -> BundleStubResult {
    let mut result = BundleStubResult {
        stubs_generated: 0,
        entry_point_path: PathBuf::new(),
        errors: Vec::new(),
    };

    let src_dir = config.output_dir.join("src");
    let entry_point_path = src_dir.join("index.ts");

    // Check if there's anything to generate
    let has_saved_bundles = !saved_bundles.is_empty();
    let has_extracted_bundles = !extracted_bundles.is_empty();

    if !has_saved_bundles && !has_extracted_bundles {
        return result;
    }

    // Detect entry points for extracted bundles
    let mut extracted_entries: Vec<(String, String)> = Vec::new();

    for bundle in extracted_bundles {
        let bundle_dir = config.output_dir.join(&bundle.bundle_name);
        let entry_point = bundle
            .entry_point
            .clone()
            .or_else(|| detect_bundle_entry_point(&bundle_dir));

        if let Some(entry) = entry_point {
            extracted_entries.push((bundle.bundle_name.clone(), entry));
        }
    }

    // Build the stub content
    let mut lines: Vec<String> = vec![
        "/**".to_string(),
        " * Auto-generated entry point".to_string(),
        " *".to_string(),
        " * This file was generated because source maps were not available for some bundles."
            .to_string(),
        " * It imports the original minified bundles and re-exports extracted sources.".to_string(),
        " */".to_string(),
        String::new(),
    ];

    // Add re-exports for extracted sources
    if !extracted_entries.is_empty() {
        lines.push("// === Extracted source entry points ===".to_string());
        lines.push("// (These were reconstructed from source maps)".to_string());

        for (bundle_name, entry_point) in &extracted_entries {
            // Calculate relative path from src/ to the bundle entry point
            // entry_point is like "src/index.ts" or "index.ts"
            // We need "../<bundle_name>/<entry_point>" without extension
            let entry_without_ext = entry_point
                .strip_suffix(".tsx")
                .or_else(|| entry_point.strip_suffix(".ts"))
                .or_else(|| entry_point.strip_suffix(".jsx"))
                .or_else(|| entry_point.strip_suffix(".js"))
                .unwrap_or(entry_point);

            let relative_path = format!("../{bundle_name}/{entry_without_ext}");
            lines.push(format!("export * from '{relative_path}';"));
        }
        lines.push(String::new());
    }

    // Add imports for minified bundles
    if has_saved_bundles {
        lines.push("// === Minified bundles (no source maps available) ===".to_string());

        // Separate JS and CSS bundles
        let js_bundles: Vec<_> = saved_bundles
            .iter()
            .filter(|b| b.bundle_type == BundleType::Script)
            .collect();
        let css_bundles: Vec<_> = saved_bundles
            .iter()
            .filter(|b| b.bundle_type == BundleType::Stylesheet)
            .collect();

        if !js_bundles.is_empty() {
            lines.push("// JavaScript bundles".to_string());
            for bundle in &js_bundles {
                // local_path is like "_bundles/navigation/index.js"
                // We need "../_bundles/navigation/index.js"
                let relative_path = format!("../{}", bundle.local_path.display());
                lines.push(format!("import '{relative_path}';"));
            }
        }

        if !css_bundles.is_empty() {
            if !js_bundles.is_empty() {
                lines.push(String::new());
            }
            lines.push("// CSS bundles".to_string());
            for bundle in &css_bundles {
                let relative_path = format!("../{}", bundle.local_path.display());
                lines.push(format!("import '{relative_path}';"));
            }
        }

        lines.push(String::new());
    }

    // Write the stub file
    if let Err(e) = switchy::fs::sync::create_dir_all(&src_dir) {
        result
            .errors
            .push(format!("Failed to create src directory: {e}"));
        return result;
    }

    let content = lines.join("\n");
    if let Err(e) = switchy::fs::sync::write(&entry_point_path, &content) {
        result
            .errors
            .push(format!("Failed to write entry point: {e}"));
        return result;
    }

    result.stubs_generated = 1;
    result.entry_point_path = entry_point_path;

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_css_classes() {
        let css = r"
            .container { display: flex; }
            .header-title { color: red; }
            .btn_primary { background: blue; }
            .123invalid { }
        ";

        let classes = extract_css_classes(css);
        assert!(classes.contains("container"));
        assert!(classes.contains("header-title"));
        assert!(classes.contains("btn_primary"));
        assert!(!classes.contains("123invalid"));
    }
}
