#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! Environment variable utilities for web2local.
//!
//! Provides helpers for reading and parsing environment variables.

use std::env;
use std::str::FromStr;

/// Returns the value of an environment variable, or `None` if not set or empty.
#[must_use]
pub fn get_env(key: &str) -> Option<String> {
    env::var(key).ok().filter(|v| !v.is_empty())
}

/// Returns the value of an environment variable, or a default if not set.
#[must_use]
pub fn get_env_or(key: &str, default: &str) -> String {
    get_env(key).unwrap_or_else(|| default.to_string())
}

/// Parses an environment variable into a type that implements `FromStr`.
///
/// Returns `None` if the variable is not set, empty, or cannot be parsed.
#[must_use]
pub fn parse_env<T: FromStr>(key: &str) -> Option<T> {
    get_env(key).and_then(|v| v.parse().ok())
}

/// Parses an environment variable into a type, or returns a default.
#[must_use]
pub fn parse_env_or<T: FromStr>(key: &str, default: T) -> T {
    parse_env(key).unwrap_or(default)
}

/// Returns `true` if an environment variable is set to a truthy value.
///
/// Truthy values: "1", "true", "yes", "on" (case-insensitive)
#[must_use]
pub fn is_env_enabled(key: &str) -> bool {
    get_env(key).is_some_and(|v| matches!(v.to_lowercase().as_str(), "1" | "true" | "yes" | "on"))
}

/// Returns `true` if an environment variable is set to a falsy value.
///
/// Falsy values: "0", "false", "no", "off" (case-insensitive)
#[must_use]
pub fn is_env_disabled(key: &str) -> bool {
    get_env(key).is_some_and(|v| matches!(v.to_lowercase().as_str(), "0" | "false" | "no" | "off"))
}

/// Returns a list of values from a comma-separated environment variable.
#[must_use]
pub fn get_env_list(key: &str) -> Vec<String> {
    get_env(key)
        .map(|v| v.split(',').map(|s| s.trim().to_string()).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    fn with_env<F, R>(key: &str, value: &str, f: F) -> R
    where
        F: FnOnce() -> R,
    {
        // SAFETY: These tests run serially via cargo test's default behavior
        // and each test uses unique environment variable names.
        unsafe {
            env::set_var(key, value);
        }
        let result = f();
        unsafe {
            env::remove_var(key);
        }
        result
    }

    fn without_env<F, R>(key: &str, f: F) -> R
    where
        F: FnOnce() -> R,
    {
        // SAFETY: These tests run serially via cargo test's default behavior
        // and each test uses unique environment variable names.
        unsafe {
            env::remove_var(key);
        }
        f()
    }

    #[test]
    fn test_get_env() {
        with_env("TEST_GET_ENV", "hello", || {
            assert_eq!(get_env("TEST_GET_ENV"), Some("hello".to_string()));
        });

        without_env("TEST_GET_ENV", || {
            assert_eq!(get_env("TEST_GET_ENV"), None);
        });

        with_env("TEST_GET_ENV_EMPTY", "", || {
            assert_eq!(get_env("TEST_GET_ENV_EMPTY"), None);
        });
    }

    #[test]
    fn test_get_env_or() {
        with_env("TEST_GET_ENV_OR", "value", || {
            assert_eq!(get_env_or("TEST_GET_ENV_OR", "default"), "value");
        });

        without_env("TEST_GET_ENV_OR", || {
            assert_eq!(get_env_or("TEST_GET_ENV_OR", "default"), "default");
        });
    }

    #[test]
    fn test_parse_env() {
        with_env("TEST_PARSE_ENV", "42", || {
            assert_eq!(parse_env::<i32>("TEST_PARSE_ENV"), Some(42));
        });

        with_env("TEST_PARSE_ENV_INVALID", "not_a_number", || {
            assert_eq!(parse_env::<i32>("TEST_PARSE_ENV_INVALID"), None);
        });

        without_env("TEST_PARSE_ENV_MISSING", || {
            assert_eq!(parse_env::<i32>("TEST_PARSE_ENV_MISSING"), None);
        });
    }

    #[test]
    fn test_is_env_enabled() {
        for truthy in &["1", "true", "TRUE", "yes", "YES", "on", "ON"] {
            with_env("TEST_ENABLED", truthy, || {
                assert!(is_env_enabled("TEST_ENABLED"), "failed for {truthy}");
            });
        }

        with_env("TEST_ENABLED_FALSE", "false", || {
            assert!(!is_env_enabled("TEST_ENABLED_FALSE"));
        });

        without_env("TEST_ENABLED_MISSING", || {
            assert!(!is_env_enabled("TEST_ENABLED_MISSING"));
        });
    }

    #[test]
    fn test_is_env_disabled() {
        for falsy in &["0", "false", "FALSE", "no", "NO", "off", "OFF"] {
            with_env("TEST_DISABLED", falsy, || {
                assert!(is_env_disabled("TEST_DISABLED"), "failed for {falsy}");
            });
        }

        with_env("TEST_DISABLED_TRUE", "true", || {
            assert!(!is_env_disabled("TEST_DISABLED_TRUE"));
        });

        without_env("TEST_DISABLED_MISSING", || {
            assert!(!is_env_disabled("TEST_DISABLED_MISSING"));
        });
    }

    #[test]
    fn test_get_env_list() {
        with_env("TEST_LIST", "a,b,c", || {
            assert_eq!(
                get_env_list("TEST_LIST"),
                vec!["a".to_string(), "b".to_string(), "c".to_string()]
            );
        });

        with_env("TEST_LIST_SPACES", " a , b , c ", || {
            assert_eq!(
                get_env_list("TEST_LIST_SPACES"),
                vec!["a".to_string(), "b".to_string(), "c".to_string()]
            );
        });

        without_env("TEST_LIST_MISSING", || {
            assert!(get_env_list("TEST_LIST_MISSING").is_empty());
        });
    }
}
