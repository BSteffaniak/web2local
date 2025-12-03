# Web2Local

A Rust toolkit for building local-first applications.

## Overview

Web2Local provides a collection of utilities and infrastructure crates for building robust, local-first Rust applications.

## Packages

| Package | Description |
|---------|-------------|
| `web2local_assert` | Custom assertion macros with better error handling |
| `web2local_env_utils` | Environment variable utilities |
| `web2local_logging` | Logging infrastructure |

## Installation

Add the desired crates to your `Cargo.toml`:

```toml
[dependencies]
web2local_assert = "0.1.0"
web2local_env_utils = "0.1.0"
web2local_logging = "0.1.0"
```

## Quick Start

```rust
use web2local_logging::{init, info};
use web2local_env_utils::get_env;

fn main() {
    // Initialize logging
    web2local_logging::init();

    // Read environment variables
    let api_url = get_env("API_URL").unwrap_or_else(|| "http://localhost:8080".to_string());

    info!("Starting application with API URL: {}", api_url);
}
```

## Development

See [DEVELOPMENT.md](DEVELOPMENT.md) for setup instructions.

## License

This project is licensed under the Mozilla Public License 2.0 - see the [LICENSE](LICENSE) file for details.
