# Development Guide

## Prerequisites

- Rust (stable) - Install via [rustup](https://rustup.rs/)
- cargo-deny (optional) - For license/dependency checking

## Setup

1. Clone the repository:
   ```bash
   git clone https://github.com/web2local/web2local.git
   cd web2local
   ```

2. Build the project:
   ```bash
   cargo build
   ```

3. Run tests:
   ```bash
   cargo test
   ```

## Common Commands

### Building

```bash
# Debug build
cargo build

# Release build
cargo build --release

# Build a specific package
cargo build -p web2local_logging
```

### Testing

```bash
# Run all tests
cargo test

# Run tests for a specific package
cargo test -p web2local_env_utils

# Run tests with output
cargo test -- --nocapture
```

### Linting

```bash
# Run clippy
cargo clippy --all-targets

# Run clippy with warnings as errors
cargo clippy --all-targets -- -D warnings

# Run clippy with all features
cargo clippy --all-targets --all-features
```

### Formatting

```bash
# Check formatting
cargo fmt -- --check

# Apply formatting
cargo fmt
```

### Dependency Checks

```bash
# Check licenses and security advisories (requires cargo-deny)
cargo deny check
```

## Project Structure

```
web2local/
├── .cargo/
│   └── config.toml      # Cargo configuration
├── packages/
│   ├── assert/          # Assertion macros
│   ├── env_utils/       # Environment utilities
│   └── logging/         # Logging infrastructure
├── Cargo.toml           # Workspace configuration
├── deny.toml            # cargo-deny configuration
├── clippy.toml          # Clippy configuration
├── taplo.toml           # TOML formatter configuration
└── rust-toolchain.toml  # Rust toolchain specification
```

## Adding a New Package

1. Create the package directory:
   ```bash
   mkdir -p packages/my_package/src
   ```

2. Create `packages/my_package/Cargo.toml`:
   ```toml
   [package]
   name = "web2local_my_package"
   authors.workspace = true
   edition.workspace = true
   license.workspace = true
   readme.workspace = true
   repository.workspace = true
   version.workspace = true
   description = "Description of my package"
   categories = ["development-tools"]
   keywords = ["keyword1", "keyword2"]

   [features]
   default = []
   fail-on-warnings = []

   [dependencies]
   ```

3. Create `packages/my_package/src/lib.rs`:
   ```rust
   #![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
   #![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
   #![allow(clippy::multiple_crate_versions)]

   //! Description of my package.
   ```

4. Add to workspace `Cargo.toml` under `[workspace.dependencies]`:
   ```toml
   web2local_my_package = { path = "packages/my_package", default-features = false }
   ```

## Adding Dependencies

When adding a new external dependency:

1. Add to root `Cargo.toml` under `[workspace.dependencies]`:
   ```toml
   some_crate = { version = "1.2.3", default-features = false }
   ```

2. Reference in package `Cargo.toml`:
   ```toml
   [dependencies]
   some_crate = { workspace = true, features = ["feature1"] }
   ```

**Important:**
- Always use `default-features = false` in workspace dependencies
- Specify the full version including patch (e.g., `"1.2.3"` not `"1.2"`)
- Verify you're using the latest stable version from crates.io
- Opt-in to specific features only as needed

## Code Style

See [AGENTS.md](AGENTS.md) for detailed code style guidelines.

Key points:
- Use `BTreeMap`/`BTreeSet` instead of `HashMap`/`HashSet`
- Add `#[must_use]` to constructors and getters (except for `Result`/`Option` return types)
- Use `thiserror` for error types
- Document all public APIs
