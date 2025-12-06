//! Config file generation stage.

#[cfg(feature = "browser")]
use std::collections::BTreeMap;

use web2local_dependency::{
    ProjectType, TsConfigOptions, generate_package_json, generate_tsconfig, to_json_string,
};
use web2local_manifest::{ProjectMetadata, generate_vite_config};

use crate::config::ExtractConfig;
use crate::error::Error;
use crate::pipeline::analyze::AnalysisResult;

/// Result of the config generation stage.
#[derive(Debug, Clone)]
pub struct GenerateResult {
    /// Files that were written.
    pub files_written: Vec<String>,
}

/// Generates config files (package.json, tsconfig.json, vite.config.ts).
///
/// If analysis is `None`, generates minimal configs for bundle-only mode.
///
/// # Errors
///
/// Returns an error if writing files fails.
pub fn generate_configs(
    analysis: Option<&AnalysisResult>,
    config: &ExtractConfig,
) -> Result<GenerateResult, Error> {
    let mut files_written = Vec::new();

    // Ensure output directory exists
    switchy::fs::sync::create_dir_all(&config.output_dir)?;

    // Generate package.json
    let package_json_path = config.output_dir.join("package.json");
    if !package_json_path.exists() {
        let content = if let Some(analysis) = analysis {
            let package_json =
                generate_package_json(&analysis.dependency_analysis, &config.hostname);
            to_json_string(&package_json)?
        } else {
            // Minimal package.json for bundle-only mode
            generate_minimal_package_json(&config.hostname)
        };

        switchy::fs::sync::write(&package_json_path, &content)?;
        files_written.push("package.json".to_string());
    }

    // Generate tsconfig.json if TypeScript is used (or in bundle-only mode)
    let uses_typescript = analysis.is_some_and(|a| a.uses_typescript);
    let uses_jsx = analysis.is_some_and(|a| a.uses_jsx);

    // Always generate tsconfig for consistency
    let tsconfig_path = config.output_dir.join("tsconfig.json");
    if !tsconfig_path.exists() {
        let content = if let Some(analysis) = analysis {
            let options = TsConfigOptions {
                base_url: Some(".".to_string()),
                ..Default::default()
            };
            let tsconfig = generate_tsconfig(&analysis.dependency_analysis, &options);
            to_json_string(&tsconfig)?
        } else {
            generate_minimal_tsconfig()
        };

        switchy::fs::sync::write(&tsconfig_path, &content)?;
        files_written.push("tsconfig.json".to_string());
    }

    // Generate vite.config.ts
    let vite_config_path = config.output_dir.join("vite.config.ts");
    if !vite_config_path.exists() {
        let project_type = analysis.map_or(ProjectType::TypeScript, |a| {
            ProjectType::detect(&a.dependency_analysis)
        });

        let metadata = ProjectMetadata {
            framework: Some(detect_framework(project_type)),
            build_tool: Some("vite".to_string()),
            uses_typescript: uses_typescript || analysis.is_none(),
            uses_jsx,
            entry_points: vec!["src/index.ts".to_string()],
            ..Default::default()
        };

        let content = generate_vite_config(&metadata);
        switchy::fs::sync::write(&vite_config_path, &content)?;
        files_written.push("vite.config.ts".to_string());
    }

    // Generate .gitignore
    let gitignore_path = config.output_dir.join(".gitignore");
    if !gitignore_path.exists() {
        let content = generate_gitignore();
        switchy::fs::sync::write(&gitignore_path, &content)?;
        files_written.push(".gitignore".to_string());
    }

    Ok(GenerateResult { files_written })
}

/// Generates a minimal package.json for bundle-only mode.
fn generate_minimal_package_json(hostname: &str) -> String {
    format!(
        r#"{{
  "name": "{hostname}-reconstructed",
  "version": "0.0.0-reconstructed",
  "private": true,
  "description": "Reconstructed from source maps",
  "type": "module",
  "scripts": {{
    "dev": "vite",
    "build": "vite build",
    "preview": "vite preview"
  }},
  "devDependencies": {{
    "typescript": "^5.6.0",
    "vite": "^5.4.0"
  }}
}}
"#
    )
}

/// Generates a minimal tsconfig.json.
fn generate_minimal_tsconfig() -> String {
    r#"{
  "compilerOptions": {
    "target": "ES2022",
    "lib": ["ES2022", "DOM", "DOM.Iterable"],
    "module": "ESNext",
    "moduleResolution": "bundler",
    "baseUrl": ".",
    "strict": false,
    "skipLibCheck": true,
    "noEmit": true,
    "esModuleInterop": true,
    "allowSyntheticDefaultImports": true,
    "resolveJsonModule": true,
    "isolatedModules": false
  },
  "include": ["**/*.ts", "**/*.tsx", "**/*.js", "**/*.jsx"],
  "exclude": ["node_modules", "**/node_modules", "dist", "build"]
}
"#
    .to_string()
}

/// Detects the framework name from the project type.
fn detect_framework(project_type: ProjectType) -> String {
    match project_type {
        ProjectType::React | ProjectType::ReactTypeScript => "react".to_string(),
        ProjectType::Vue => "vue".to_string(),
        ProjectType::Solid => "solid".to_string(),
        ProjectType::Svelte => "svelte".to_string(),
        ProjectType::Angular => "angular".to_string(),
        ProjectType::JavaScript | ProjectType::TypeScript => "vanilla".to_string(),
    }
}

/// Generates a standard .gitignore for the extracted project.
fn generate_gitignore() -> String {
    r"# Dependencies
node_modules/

# Build output
dist/
build/

# Local env files
.env
.env.local
.env.*.local

# Editor directories
.idea/
.vscode/
*.swp
*.swo

# OS files
.DS_Store
Thumbs.db

# Logs
*.log
npm-debug.log*

# Cache
.cache/
.web2local-manifest.json
"
    .to_string()
}

/// Information about a bundle for clean HTML generation.
#[cfg(feature = "browser")]
#[derive(Debug, Clone)]
pub struct BundleEntry {
    /// The local path to the bundle (e.g., `_bundles/navigation/index.js`).
    pub local_path: String,
    /// Whether this is a JavaScript bundle (true) or CSS (false).
    pub is_script: bool,
}

/// Metadata extracted from the captured HTML for generating clean HTML.
#[cfg(feature = "browser")]
#[derive(Debug, Clone, Default)]
pub struct HtmlMetadata {
    /// Page title.
    pub title: Option<String>,
    /// Meta tags to preserve (name/property -> content).
    pub meta_tags: BTreeMap<String, String>,
    /// Link tags for favicons, manifest, etc.
    pub link_tags: Vec<LinkTag>,
    /// Entry point bundles to load.
    pub bundles: Vec<BundleEntry>,
}

/// A link tag to include in the clean HTML.
#[cfg(feature = "browser")]
#[derive(Debug, Clone)]
pub struct LinkTag {
    /// The rel attribute.
    pub rel: String,
    /// The href attribute.
    pub href: String,
    /// Optional type attribute.
    pub tag_type: Option<String>,
    /// Optional crossorigin attribute.
    pub crossorigin: Option<String>,
}

/// Generates a clean index.html for Vite development.
///
/// This HTML file contains only the essential metadata and references
/// the entry point bundle(s) for development.
#[cfg(feature = "browser")]
#[must_use]
pub fn generate_clean_html(metadata: &HtmlMetadata) -> String {
    use std::fmt::Write;

    let mut html = String::from("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n");
    html.push_str("  <meta charset=\"UTF-8\" />\n");
    html.push_str(
        "  <meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\" />\n",
    );

    // Add title
    if let Some(title) = &metadata.title {
        let _ = writeln!(html, "  <title>{}</title>", escape_html(title));
    }

    // Add meta tags (sorted for consistency)
    for (key, value) in &metadata.meta_tags {
        // Determine if this is a name or property attribute
        let attr = if key.starts_with("og:") || key.starts_with("twitter:") {
            "property"
        } else {
            "name"
        };
        let _ = writeln!(
            html,
            "  <meta {attr}=\"{}\" content=\"{}\"/>",
            escape_html(key),
            escape_html(value)
        );
    }

    // Add link tags
    for link in &metadata.link_tags {
        let mut tag = format!(
            "  <link rel=\"{}\" href=\"{}\"",
            link.rel,
            escape_html(&link.href)
        );
        if let Some(t) = &link.tag_type {
            let _ = write!(tag, " type=\"{t}\"");
        }
        if let Some(co) = &link.crossorigin {
            let _ = write!(tag, " crossorigin=\"{co}\"");
        }
        tag.push_str("/>\n");
        html.push_str(&tag);
    }

    // Add CSS bundles
    for bundle in &metadata.bundles {
        if !bundle.is_script {
            let _ = writeln!(
                html,
                "  <link rel=\"stylesheet\" href=\"/{}\"/>",
                bundle.local_path
            );
        }
    }

    html.push_str("</head>\n<body>\n");
    html.push_str("  <div id=\"root\"></div>\n");

    // Add script bundles
    for bundle in &metadata.bundles {
        if bundle.is_script {
            let _ = writeln!(
                html,
                "  <script type=\"module\" src=\"/{}\"></script>",
                bundle.local_path
            );
        }
    }

    html.push_str("</body>\n</html>\n");
    html
}

/// Escapes HTML special characters.
#[cfg(feature = "browser")]
fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Manifest for the `_server` directory.
#[cfg(feature = "browser")]
#[derive(Debug, Clone)]
pub struct ServerManifest {
    /// The name/hostname of the captured site.
    pub name: String,
    /// The source URL that was captured.
    pub source_url: String,
    /// When the capture occurred.
    pub captured_at: String,
    /// Number of static assets captured.
    pub asset_count: usize,
    /// Total bytes of static assets.
    pub asset_bytes: u64,
}

#[cfg(feature = "browser")]
impl ServerManifest {
    /// Creates a new manifest with the current timestamp.
    #[must_use]
    pub fn new(name: String, source_url: String, asset_count: usize, asset_bytes: u64) -> Self {
        Self {
            name,
            source_url,
            captured_at: format_timestamp(switchy::time::now()),
            asset_count,
            asset_bytes,
        }
    }

    /// Serializes the manifest to JSON.
    #[must_use]
    pub fn to_json(&self) -> String {
        format!(
            r#"{{
  "name": "{}",
  "sourceUrl": "{}",
  "capturedAt": "{}",
  "server": {{
    "defaultPort": 3000,
    "cors": true
  }},
  "routes": {{
    "api": "/api",
    "static": "/"
  }},
  "static": {{
    "enabled": true,
    "entrypoint": "index.html",
    "assetCount": {},
    "assetBytes": {}
  }}
}}
"#,
            escape_json(&self.name),
            escape_json(&self.source_url),
            self.captured_at,
            self.asset_count,
            self.asset_bytes
        )
    }
}

/// Formats a `SystemTime` as an ISO 8601 timestamp.
#[cfg(feature = "browser")]
fn format_timestamp(time: std::time::SystemTime) -> String {
    use std::time::UNIX_EPOCH;

    let duration = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = duration.as_secs();

    // Calculate date components
    // Days since Unix epoch
    let days = secs / 86400;
    let remaining_secs = secs % 86400;

    // Time components
    let hours = remaining_secs / 3600;
    let minutes = (remaining_secs % 3600) / 60;
    let seconds = remaining_secs % 60;

    // Calculate year, month, day from days since epoch
    // This is a simplified calculation that handles leap years
    let (year, month, day) = days_to_ymd(days);

    format!("{year:04}-{month:02}-{day:02}T{hours:02}:{minutes:02}:{seconds:02}Z")
}

/// Converts days since Unix epoch to (year, month, day).
#[cfg(feature = "browser")]
fn days_to_ymd(days: u64) -> (u64, u64, u64) {
    // Start from 1970-01-01
    let mut remaining_days = days;
    let mut year = 1970u64;

    loop {
        let days_in_year = if is_leap_year(year) { 366 } else { 365 };
        if remaining_days < days_in_year {
            break;
        }
        remaining_days -= days_in_year;
        year += 1;
    }

    // Find month and day
    let is_leap = is_leap_year(year);
    let days_in_months: [u64; 12] = if is_leap {
        [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
    } else {
        [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
    };

    let mut month = 1u64;
    for days_in_month in days_in_months {
        if remaining_days < days_in_month {
            break;
        }
        remaining_days -= days_in_month;
        month += 1;
    }

    let day = remaining_days + 1; // Days are 1-indexed

    (year, month, day)
}

/// Returns true if the year is a leap year.
#[cfg(feature = "browser")]
#[allow(clippy::manual_is_multiple_of)] // modulo is required for const fn
const fn is_leap_year(year: u64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

/// Escapes JSON string special characters.
#[cfg(feature = "browser")]
fn escape_json(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}
