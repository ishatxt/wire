//! Sandboxed pure-Rust WebAssembly plugin engine for `wire` v2.0.
//!
//! Uses `wasmi` with fuel metering and linear-memory caps so third-party plugins
//! cannot escape their sandbox, block indefinitely, or consume unbounded RAM.

pub mod runtime;

pub use runtime::{
    PluginInfo, PluginManager, PluginManifest, DEFAULT_FUEL_LIMIT, DEFAULT_MAX_MEMORY_BYTES,
};
