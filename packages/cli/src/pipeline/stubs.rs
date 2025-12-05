//! Stub generation stage.

use std::collections::BTreeSet;
use std::path::Path;

use web2local_stub::{StubConfig, StubType, generate_stub};

use crate::config::ExtractConfig;
use crate::error::Error;
use crate::pipeline::analyze::AnalysisResult;

/// Result of the stub generation stage.
#[derive(Debug, Clone)]
pub struct StubResult {
    /// Number of stubs written.
    pub stubs_written: usize,

    /// Paths of stubs written.
    #[allow(dead_code)]
    pub stub_paths: Vec<String>,
}

/// Generates stubs for missing modules.
///
/// # Errors
///
/// Returns an error if writing stubs fails.
pub fn generate_stubs(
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
