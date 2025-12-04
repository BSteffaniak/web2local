#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! Memory and disk caching utilities for web2local.
//!
//! Provides a two-tier caching system with an in-memory LRU cache backed by
//! optional disk persistence with TTL-based expiration.

use std::collections::BTreeMap;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use lru::LruCache;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

/// Cache errors.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// IO error during disk cache operations.
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    /// JSON serialization/deserialization error.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// Cache entry has expired.
    #[error("Cache entry expired")]
    Expired,

    /// Cache entry not found.
    #[error("Cache entry not found")]
    NotFound,
}

/// A cached entry with metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheEntry<T> {
    /// The cached value.
    pub value: T,
    /// When this entry was created.
    pub created_at: SystemTime,
    /// Time-to-live for this entry.
    pub ttl: Duration,
}

impl<T> CacheEntry<T> {
    /// Creates a new cache entry.
    #[must_use]
    pub fn new(value: T, ttl: Duration) -> Self {
        Self {
            value,
            created_at: switchy::time::now(),
            ttl,
        }
    }

    /// Returns whether this entry has expired.
    #[must_use]
    pub fn is_expired(&self) -> bool {
        let now = switchy::time::now();
        now.duration_since(self.created_at)
            .map(|elapsed| elapsed > self.ttl)
            .unwrap_or(true)
    }
}

/// Configuration for the cache.
#[derive(Debug, Clone)]
pub struct CacheConfig {
    /// Maximum number of entries in the memory cache.
    pub memory_capacity: NonZeroUsize,
    /// Directory for disk cache storage.
    pub disk_cache_dir: Option<PathBuf>,
    /// Default TTL for cache entries.
    pub default_ttl: Duration,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            memory_capacity: NonZeroUsize::new(1000).expect("1000 is non-zero"),
            disk_cache_dir: None,
            default_ttl: Duration::from_secs(3600), // 1 hour
        }
    }
}

/// A two-tier cache with LRU memory cache and optional disk persistence.
pub struct Cache<T> {
    memory: Mutex<LruCache<String, CacheEntry<T>>>,
    config: CacheConfig,
}

impl<T: Clone + Serialize + DeserializeOwned> Cache<T> {
    /// Creates a new cache with the given configuration.
    #[must_use]
    pub fn new(config: CacheConfig) -> Self {
        Self {
            memory: Mutex::new(LruCache::new(config.memory_capacity)),
            config,
        }
    }

    /// Creates a new cache with default configuration.
    #[must_use]
    pub fn with_defaults() -> Self {
        Self::new(CacheConfig::default())
    }

    /// Generates a cache key from a string.
    #[must_use]
    pub fn key(input: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(input.as_bytes());
        let result = hasher.finalize();
        hex_encode(&result)
    }

    /// Gets a value from the cache.
    ///
    /// Checks memory first, then disk if configured.
    ///
    /// # Errors
    ///
    /// * If the entry is not found
    /// * If the entry has expired
    /// * If there's an IO error reading from disk
    ///
    /// # Panics
    ///
    /// * If the internal mutex is poisoned (should not happen in normal use)
    pub fn get(&self, key: &str) -> Result<T, Error> {
        // Try memory cache first
        {
            let mut memory = self.memory.lock().expect("cache lock poisoned");
            if let Some(entry) = memory.get(key) {
                if entry.is_expired() {
                    memory.pop(key);
                } else {
                    return Ok(entry.value.clone());
                }
            }
            drop(memory);
        }

        // Try disk cache
        if let Some(ref cache_dir) = self.config.disk_cache_dir {
            let path = cache_dir.join(key);
            if path.exists() {
                let content = switchy::fs::sync::read_to_string(&path)?;
                let entry: CacheEntry<T> = serde_json::from_str(&content)?;

                if entry.is_expired() {
                    let _ = std::fs::remove_file(&path);
                    return Err(Error::Expired);
                }

                // Promote to memory cache
                self.memory
                    .lock()
                    .expect("cache lock poisoned")
                    .put(key.to_string(), entry.clone());

                return Ok(entry.value);
            }
        }

        Err(Error::NotFound)
    }

    /// Sets a value in the cache with the default TTL.
    ///
    /// # Errors
    ///
    /// * If there's an IO error writing to disk
    pub fn set(&self, key: &str, value: T) -> Result<(), Error> {
        self.set_with_ttl(key, value, self.config.default_ttl)
    }

    /// Sets a value in the cache with a custom TTL.
    ///
    /// # Errors
    ///
    /// * If there's an IO error writing to disk
    ///
    /// # Panics
    ///
    /// * If the internal mutex is poisoned (should not happen in normal use)
    pub fn set_with_ttl(&self, key: &str, value: T, ttl: Duration) -> Result<(), Error> {
        let entry = CacheEntry::new(value, ttl);

        // Store in memory
        {
            let mut memory = self.memory.lock().expect("cache lock poisoned");
            memory.put(key.to_string(), entry.clone());
        }

        // Store on disk if configured
        if let Some(ref cache_dir) = self.config.disk_cache_dir {
            switchy::fs::sync::create_dir_all(cache_dir)?;
            let path = cache_dir.join(key);
            let content = serde_json::to_string(&entry)?;
            switchy::fs::sync::write(&path, content)?;
        }

        Ok(())
    }

    /// Removes a value from the cache.
    ///
    /// # Errors
    ///
    /// * If there's an IO error removing from disk
    ///
    /// # Panics
    ///
    /// * If the internal mutex is poisoned (should not happen in normal use)
    pub fn remove(&self, key: &str) -> Result<(), Error> {
        {
            let mut memory = self.memory.lock().expect("cache lock poisoned");
            memory.pop(key);
        }

        if let Some(ref cache_dir) = self.config.disk_cache_dir {
            let path = cache_dir.join(key);
            if path.exists() {
                std::fs::remove_file(&path)?;
            }
        }

        Ok(())
    }

    /// Clears all entries from the cache.
    ///
    /// # Errors
    ///
    /// * If there's an IO error clearing the disk cache
    ///
    /// # Panics
    ///
    /// * If the internal mutex is poisoned (should not happen in normal use)
    pub fn clear(&self) -> Result<(), Error> {
        {
            let mut memory = self.memory.lock().expect("cache lock poisoned");
            memory.clear();
        }

        if let Some(ref cache_dir) = self.config.disk_cache_dir
            && cache_dir.exists()
        {
            switchy::fs::sync::remove_dir_all(cache_dir)?;
        }

        Ok(())
    }

    /// Returns the number of entries in the memory cache.
    ///
    /// # Panics
    ///
    /// * If the internal mutex is poisoned (should not happen in normal use)
    #[must_use]
    pub fn memory_len(&self) -> usize {
        self.memory.lock().expect("cache lock poisoned").len()
    }
}

/// A simple string-keyed cache for HTTP responses.
pub type HttpCache = Cache<CachedResponse>;

/// A cached HTTP response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedResponse {
    /// The response body.
    pub body: String,
    /// Response headers.
    pub headers: BTreeMap<String, String>,
    /// HTTP status code.
    pub status: u16,
}

/// Encodes bytes as a hex string.
fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cache_key_generation() {
        let key1 = Cache::<String>::key("https://example.com/file.js");
        let key2 = Cache::<String>::key("https://example.com/file.js");
        let key3 = Cache::<String>::key("https://example.com/other.js");

        assert_eq!(key1, key2);
        assert_ne!(key1, key3);
        assert_eq!(key1.len(), 64); // SHA256 produces 32 bytes = 64 hex chars
    }

    #[test]
    fn test_memory_cache() {
        let cache: Cache<String> = Cache::with_defaults();

        cache.set("key1", "value1".to_string()).unwrap();
        assert_eq!(cache.get("key1").unwrap(), "value1");

        cache.remove("key1").unwrap();
        assert!(cache.get("key1").is_err());
    }

    #[test]
    fn test_cache_entry_expiration() {
        let entry = CacheEntry::new("test".to_string(), Duration::from_secs(0));
        std::thread::sleep(Duration::from_millis(10));
        assert!(entry.is_expired());

        let entry2 = CacheEntry::new("test".to_string(), Duration::from_secs(3600));
        assert!(!entry2.is_expired());
    }

    #[test]
    fn test_cache_clear() {
        let cache: Cache<String> = Cache::with_defaults();

        cache.set("key1", "value1".to_string()).unwrap();
        cache.set("key2", "value2".to_string()).unwrap();

        assert_eq!(cache.memory_len(), 2);

        cache.clear().unwrap();
        assert_eq!(cache.memory_len(), 0);
    }
}
