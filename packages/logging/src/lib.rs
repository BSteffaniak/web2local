#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! Logging infrastructure for web2local.
//!
//! Provides logging initialization and re-exports the `log` crate macros.

pub use log::{Level, LevelFilter, debug, error, info, trace, warn};

/// Initializes the logging system.
///
/// Uses `pretty_env_logger` if the feature is enabled, otherwise does nothing.
/// The log level can be controlled via the `RUST_LOG` environment variable.
///
/// # Example
///
/// ```
/// web2local_logging::init();
/// web2local_logging::info!("Application started");
/// ```
pub fn init() {
    #[cfg(feature = "pretty_env_logger")]
    {
        let _ = pretty_env_logger::try_init();
    }
}

/// Initializes the logging system with a default filter level.
///
/// If `RUST_LOG` is not set, uses the provided default level.
pub fn init_with_default(default_level: LevelFilter) {
    #[cfg(feature = "pretty_env_logger")]
    {
        let _ = pretty_env_logger::formatted_builder()
            .filter_level(default_level)
            .parse_default_env()
            .try_init();
    }

    #[cfg(not(feature = "pretty_env_logger"))]
    {
        let _ = default_level;
    }
}

/// Initializes logging with verbose mode support.
///
/// - If `verbose` is `true`, sets default level to `Debug`.
/// - If `verbose` is `false`, sets default level to `Warn`.
///
/// The `RUST_LOG` environment variable still overrides if set.
pub fn init_verbose(verbose: bool) {
    let level = if verbose {
        LevelFilter::Debug
    } else {
        LevelFilter::Warn
    };
    init_with_default(level);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_init_does_not_panic() {
        // Just ensure init doesn't panic when called multiple times
        init();
        init();
    }

    #[test]
    fn test_init_with_default_does_not_panic() {
        init_with_default(LevelFilter::Info);
    }

    #[test]
    fn test_log_macros_compile() {
        // These just need to compile - they may not actually log without init
        trace!("trace message");
        debug!("debug message");
        info!("info message");
        warn!("warn message");
        error!("error message");
    }
}
