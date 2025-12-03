#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! Custom assertion macros for web2local.
//!
//! Provides assertion utilities with better error messages and debugging support.

/// Asserts that a condition is true, with a custom error message.
///
/// Similar to `assert!` but provides more context in error messages.
#[macro_export]
macro_rules! assert_or_err {
    ($cond:expr, $err:expr) => {
        if !$cond {
            return Err($err.into());
        }
    };
    ($cond:expr, $err:expr, $($arg:tt)*) => {
        if !$cond {
            return Err($err(format!($($arg)*)).into());
        }
    };
}

/// Asserts that two values are equal, returning an error if not.
#[macro_export]
macro_rules! assert_eq_or_err {
    ($left:expr, $right:expr, $err:expr) => {
        if $left != $right {
            return Err($err.into());
        }
    };
}

/// Asserts that an `Option` is `Some`, returning the inner value or an error.
#[macro_export]
macro_rules! assert_some_or_err {
    ($opt:expr, $err:expr) => {
        match $opt {
            Some(val) => val,
            None => return Err($err.into()),
        }
    };
}

/// Asserts that a `Result` is `Ok`, returning the inner value or a custom error.
#[macro_export]
macro_rules! assert_ok_or_err {
    ($result:expr, $err:expr) => {
        match $result {
            Ok(val) => val,
            Err(_) => return Err($err.into()),
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq)]
    struct TestError(String);

    impl From<&str> for TestError {
        fn from(s: &str) -> Self {
            Self(s.to_string())
        }
    }

    impl From<String> for TestError {
        fn from(s: String) -> Self {
            Self(s)
        }
    }

    fn test_assert_or_err(cond: bool) -> Result<(), TestError> {
        assert_or_err!(cond, "condition failed");
        Ok(())
    }

    fn test_assert_eq_or_err(a: i32, b: i32) -> Result<(), TestError> {
        assert_eq_or_err!(a, b, "values not equal");
        Ok(())
    }

    fn test_assert_some_or_err(opt: Option<i32>) -> Result<i32, TestError> {
        let val = assert_some_or_err!(opt, "option was none");
        Ok(val)
    }

    fn test_assert_ok_or_err(result: Result<i32, &str>) -> Result<i32, TestError> {
        let val = assert_ok_or_err!(result, "result was err");
        Ok(val)
    }

    #[test]
    fn test_assert_or_err_pass() {
        assert!(test_assert_or_err(true).is_ok());
    }

    #[test]
    fn test_assert_or_err_fail() {
        assert_eq!(
            test_assert_or_err(false),
            Err(TestError("condition failed".to_string()))
        );
    }

    #[test]
    fn test_assert_eq_or_err_pass() {
        assert!(test_assert_eq_or_err(1, 1).is_ok());
    }

    #[test]
    fn test_assert_eq_or_err_fail() {
        assert_eq!(
            test_assert_eq_or_err(1, 2),
            Err(TestError("values not equal".to_string()))
        );
    }

    #[test]
    fn test_assert_some_or_err_pass() {
        assert_eq!(test_assert_some_or_err(Some(42)), Ok(42));
    }

    #[test]
    fn test_assert_some_or_err_fail() {
        assert_eq!(
            test_assert_some_or_err(None),
            Err(TestError("option was none".to_string()))
        );
    }

    #[test]
    fn test_assert_ok_or_err_pass() {
        assert_eq!(test_assert_ok_or_err(Ok(42)), Ok(42));
    }

    #[test]
    fn test_assert_ok_or_err_fail() {
        assert_eq!(
            test_assert_ok_or_err(Err("original error")),
            Err(TestError("result was err".to_string()))
        );
    }
}
