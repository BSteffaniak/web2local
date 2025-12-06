//! Config file generation stage.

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
