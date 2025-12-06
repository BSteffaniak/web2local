//! Output formatting for human-readable and JSON output.

use std::collections::BTreeMap;
use std::io::Write;
use std::time::Duration;

use colored::Colorize;
use indicatif::{ProgressBar, ProgressStyle};
use serde::Serialize;

use crate::pipeline::PipelineResult;

/// JSON output structure for the extraction result.
#[derive(Debug, Serialize)]
pub struct JsonOutput {
    /// Whether the extraction was successful.
    pub success: bool,

    /// The source URL.
    pub source_url: String,

    /// Output directory path.
    pub output_dir: String,

    /// Statistics about the extraction.
    pub stats: JsonStats,

    /// Warnings encountered during extraction.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,

    /// Errors encountered during extraction.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,

    /// Dependencies detected.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub dependencies: BTreeMap<String, String>,

    /// Files generated.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub generated_files: Vec<String>,
}

/// Statistics in JSON output.
#[derive(Debug, Serialize)]
pub struct JsonStats {
    /// Number of bundles discovered.
    pub bundles_found: usize,

    /// Number of bundles with source maps.
    pub bundles_with_maps: usize,

    /// Number of bundles saved to `_bundles/`.
    pub bundles_saved: usize,

    /// Total bytes of saved bundles.
    pub bundles_saved_bytes: u64,

    /// Total source files extracted.
    pub source_files: usize,

    /// Files written to disk.
    pub files_written: usize,

    /// Files skipped (unchanged).
    pub files_skipped: usize,

    /// Number of stubs generated.
    pub stubs_generated: usize,

    /// Duration in milliseconds.
    pub duration_ms: u128,
}

/// Creates a spinner progress indicator.
#[must_use]
pub fn create_spinner(message: &str) -> ProgressBar {
    let spinner = ProgressBar::new_spinner();
    spinner.set_style(
        ProgressStyle::default_spinner()
            .template("{spinner:.cyan} {msg}")
            .expect("valid template"),
    );
    spinner.set_message(message.to_string());
    spinner.enable_steady_tick(Duration::from_millis(100));
    spinner
}

/// Creates a progress bar.
#[must_use]
pub fn create_progress_bar(len: u64, message: &str) -> ProgressBar {
    let bar = ProgressBar::new(len);
    bar.set_style(
        ProgressStyle::default_bar()
            .template("{spinner:.cyan} [{bar:40.cyan/blue}] {pos}/{len} {msg}")
            .expect("valid template")
            .progress_chars("##-"),
    );
    bar.set_message(message.to_string());
    bar
}

/// Prints the extraction header.
pub fn print_header(url: &str) {
    println!(
        "{} Extracting source maps from {}",
        "->".cyan(),
        url.bright_blue()
    );
}

/// Prints a success message.
pub fn print_success(message: &str) {
    println!("{} {}", "ok".green(), message);
}

/// Prints an info message.
pub fn print_info(message: &str) {
    println!("{} {}", "->".cyan(), message);
}

/// Prints a warning message.
pub fn print_warning(message: &str) {
    println!("{} {}", "!".yellow(), message);
}

/// Prints an error message.
pub fn print_error(message: &str) {
    eprintln!("{} {}", "error".red().bold(), message);
}

/// Formats bytes into a human-readable string.
#[allow(clippy::cast_precision_loss)]
fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;

    if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} B")
    }
}

/// Prints the final summary.
pub fn print_summary(result: &PipelineResult, duration: Duration) {
    println!();
    println!("{}", "Extraction complete!".green().bold());
    println!(
        "  {} Bundles found: {}",
        "-".cyan(),
        result.stats.bundles_found
    );
    println!(
        "  {} With source maps: {}",
        "-".cyan(),
        result.stats.bundles_with_maps
    );

    if result.stats.bundles_saved > 0 {
        println!(
            "  {} Bundles saved: {} ({})",
            "-".cyan(),
            result.stats.bundles_saved.to_string().yellow(),
            format_bytes(result.stats.bundles_saved_bytes)
        );
    }

    if result.stats.source_files > 0 {
        println!(
            "  {} Source files found: {}",
            "-".cyan(),
            result.stats.source_files
        );
        println!(
            "  {} Files written: {}",
            "-".cyan(),
            result.stats.files_written.to_string().green()
        );
    }

    if result.stats.files_skipped > 0 {
        println!(
            "  {} Files skipped (unchanged): {}",
            "-".cyan(),
            result.stats.files_skipped.to_string().yellow()
        );
    }

    if result.stats.stubs_generated > 0 {
        println!(
            "  {} Stubs generated: {}",
            "-".cyan(),
            result.stats.stubs_generated
        );
    }

    if !result.dependencies.is_empty() {
        println!(
            "  {} Dependencies detected: {}",
            "-".cyan(),
            result.dependencies.len()
        );
    }

    if !result.generated_files.is_empty() {
        println!(
            "  {} Config files generated: {}",
            "-".cyan(),
            result.generated_files.len()
        );
    }

    println!(
        "  {} Output directory: {}",
        "-".cyan(),
        result.output_dir.display().to_string().bright_blue()
    );

    println!("  {} Duration: {:.2}s", "-".cyan(), duration.as_secs_f64());

    // Print warnings
    if !result.warnings.is_empty() {
        println!();
        println!("{}", "Warnings:".yellow().bold());
        for warning in &result.warnings {
            println!("  {} {}", "!".yellow(), warning);
        }
    }

    // Print errors
    if !result.errors.is_empty() {
        println!();
        println!("{}", "Errors:".red().bold());
        for error in &result.errors {
            println!("  {} {}", "x".red(), error);
        }
    }
}

/// Outputs the result as JSON to stdout.
///
/// # Errors
///
/// Returns an error if JSON serialization fails.
pub fn output_json(result: &PipelineResult, duration: Duration) -> Result<(), serde_json::Error> {
    let output = JsonOutput {
        success: result.errors.is_empty(),
        source_url: result.source_url.clone(),
        output_dir: result.output_dir.display().to_string(),
        stats: JsonStats {
            bundles_found: result.stats.bundles_found,
            bundles_with_maps: result.stats.bundles_with_maps,
            bundles_saved: result.stats.bundles_saved,
            bundles_saved_bytes: result.stats.bundles_saved_bytes,
            source_files: result.stats.source_files,
            files_written: result.stats.files_written,
            files_skipped: result.stats.files_skipped,
            stubs_generated: result.stats.stubs_generated,
            duration_ms: duration.as_millis(),
        },
        warnings: result.warnings.clone(),
        errors: result.errors.clone(),
        dependencies: result.dependencies.clone(),
        generated_files: result.generated_files.clone(),
    };

    let json = serde_json::to_string_pretty(&output)?;
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "{json}").ok();
    Ok(())
}

/// Prompts the user for confirmation.
///
/// Returns `true` if the user confirms, `false` otherwise.
#[must_use]
pub fn prompt_overwrite(path: &str) -> bool {
    use dialoguer::Confirm;

    Confirm::new()
        .with_prompt(format!(
            "Output directory '{path}' already exists. Overwrite?"
        ))
        .default(false)
        .interact()
        .unwrap_or(false)
}
