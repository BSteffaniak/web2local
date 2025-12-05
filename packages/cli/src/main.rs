#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! CLI tool for extracting source code from JavaScript source maps.

mod config;
mod error;
mod output;
mod pipeline;

use std::time::Instant;

use clap::Parser;

use config::{Cli, Commands, ExtractConfig};
use error::Error;
use output::{output_json, print_error, print_header, print_summary};
use pipeline::{Pipeline, check_output_directory};

#[switchy::unsync::main]
async fn main() {
    let cli = Cli::parse();

    // Extract verbose flag before processing commands
    let verbose = match &cli.command {
        Commands::Extract(args) => args.verbose,
    };

    // Initialize logging with verbose mode support
    web2local_logging::init_verbose(verbose);

    let result = match cli.command {
        Commands::Extract(args) => {
            let config = match ExtractConfig::from_args(&args) {
                Ok(c) => c,
                Err(e) => {
                    print_error(&format!("Invalid URL: {e}"));
                    std::process::exit(1);
                }
            };
            run_extract(config).await
        }
    };

    if let Err(e) = result {
        print_error(&e.to_string());
        std::process::exit(1);
    }
}

async fn run_extract(config: ExtractConfig) -> Result<(), Error> {
    let json_output = config.json_output;
    let start = Instant::now();

    // Print header (unless JSON mode)
    if !json_output {
        print_header(&config.url);
    }

    // Check output directory exists
    check_output_directory(&config)?;

    // Create and run pipeline
    let pipeline = Pipeline::new(config);
    let result = pipeline.run().await;

    let duration = start.elapsed();

    match result {
        Ok(result) => {
            if json_output {
                output_json(&result, duration)?;
            } else {
                print_summary(&result, duration);
            }
            Ok(())
        }
        Err(e) => {
            if e.is_warning() {
                // For warnings like "no bundles found", still report but don't fail hard
                if json_output {
                    // Create a minimal result for JSON output
                    let empty_result = pipeline::PipelineResult {
                        source_url: String::new(),
                        output_dir: std::path::PathBuf::new(),
                        stats: pipeline::PipelineStats::default(),
                        dependencies: std::collections::BTreeMap::new(),
                        generated_files: Vec::new(),
                        warnings: vec![e.to_string()],
                        errors: Vec::new(),
                    };
                    output_json(&empty_result, duration)?;
                } else {
                    output::print_warning(&e.to_string());
                }
                Ok(())
            } else {
                Err(e)
            }
        }
    }
}
