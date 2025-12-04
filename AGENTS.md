# Web2Local Agent Guidelines

## Build/Test Commands

- **Rust build**: `cargo build`
- **Rust test**: `cargo test` (all packages), `cargo test -p <package>` (single package)
- **Rust lint**: `cargo clippy --all-targets`
- **Rust lint enforce no warnings**: `cargo clippy --all-targets -- -D warnings`
- **Format**: `cargo fmt` (Rust) for ALL packages in the workspace

## Code Style Guidelines

### Rust Patterns

- **Collections**: Always use `BTreeMap`/`BTreeSet`, never `HashMap`/`HashSet`
- **Dependencies**: Use `workspace = true`, never path dependencies or inline versions
- **New Dependencies**: When adding a new dependency:
    - Add to workspace `Cargo.toml` with `default-features = false`
    - Specify full version including patch (e.g., `"0.4.28"` not `"0.4"`)
    - Verify you're using the LATEST stable version from crates.io
    - In package `Cargo.toml`, use `workspace = true` and opt-in to specific features only
- **Clippy**: Required in every package:
    ```rust
    #![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
    #![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
    #![allow(clippy::multiple_crate_versions)]
    ```
- **Rustdoc Error docs**: Use asterisks (\*) for bullet points, document all error conditions
- **Must use**: Add `#[must_use]` to constructors and getters that return types OTHER THAN Result or Option. **CRITICAL**: Do NOT add `#[must_use]` to functions returning Result or Option types - these types are already marked `#[must_use]` and adding the attribute to the function is redundant and will trigger clippy warnings.
- **Error Handling**: Use `thiserror` for error types. Feature-gate error variants when they depend on optional features.
- **Switchy**: Use the `switchy` crate for async runtime, HTTP, time, filesystem, and other abstractions:
    - **CRITICAL**: Never use `tokio`, `async-std`, or `reqwest` directly - always use switchy abstractions
    - Always depend on the root `switchy` package, never individual sub-crates (`switchy_async`, `switchy_http`, etc.)
    - Enable features on `switchy` itself (e.g., `"async-tokio"`, `"http-reqwest"`)
    - Access via `switchy::` namespace:
        - `switchy::unsync::*` - Async runtime (spawn, sleep, select!, join!)
        - `switchy::http::*` - HTTP client
        - `switchy::fs::sync::*` - Sync filesystem operations
        - `switchy::fs::unsync::*` - Async filesystem operations
        - `switchy::tcp::*` - TCP networking
        - `switchy::time::*` - Time utilities
    - **Entry points**: Use `#[switchy::unsync::main]` not `#[tokio::main]`
    - **Tests**: Use `#[switchy::unsync::test]` not `#[tokio::test]`
    - **Common features**:
        - `async-tokio` - Tokio runtime (required for async)
        - `async-macros` - `select!`, `join!`, `try_join!` macros
        - `async-time` - Sleep, interval, timeout
        - `async-rt-multi-thread` - Multi-threaded runtime (for CLI binaries)
        - `fs-tokio` - Async filesystem operations
        - `http-reqwest` - HTTP client via reqwest
        - `http-json` - JSON request/response bodies
        - `time-std` - Standard library time
        - `simulator` - Deterministic testing mode (for tests)

### Package Organization

- **Naming**: All packages use underscore naming (`web2local_*`)
- **Features**: Always include `fail-on-warnings = []` feature
- **Serde**: Use `SCREAMING_SNAKE_CASE` for rename attributes

### Testing

- Use `#[cfg(test)]` modules for unit tests
- Integration tests go in `tests/` directory

### Documentation

- Document all public APIs with comprehensive error information
- Include examples for complex functions
- **Version numbers**: Always specify full version numbers including patch version (e.g., `0.1.0` not `0.1`) in README installation examples
