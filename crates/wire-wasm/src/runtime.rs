//! Fuel-metered, memory-capped WASM plugin loader and JSON-in/JSON-out ABI executor.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::RwLock;
use wasmi::{Config, Engine, Linker, Module, Store, StoreLimits, StoreLimitsBuilder};

/// Default instruction fuel budget per plugin invocation.
pub const DEFAULT_FUEL_LIMIT: u64 = 500_000;
/// Default linear memory cap per plugin invocation (16 MiB).
pub const DEFAULT_MAX_MEMORY_BYTES: usize = 16 * 1024 * 1024;

/// Sidecar `<name>.json` manifest describing a `.wasm` plugin's MCP tool contract.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginManifest {
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_fuel")]
    pub fuel_limit: u64,
    #[serde(default = "default_mem")]
    pub max_memory_bytes: usize,
    #[serde(default)]
    pub input_schema: Option<Value>,
}

fn default_version() -> String {
    "0.1.0".to_string()
}

fn default_true() -> bool {
    true
}

fn default_fuel() -> u64 {
    DEFAULT_FUEL_LIMIT
}

fn default_mem() -> usize {
    DEFAULT_MAX_MEMORY_BYTES
}

/// Public plugin metadata returned by `GET /api/plugins` and `wire plugin list`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginInfo {
    pub name: String,
    pub tool_name: String,
    pub version: String,
    pub description: String,
    pub enabled: bool,
    pub fuel_limit: u64,
    pub max_memory_bytes: usize,
    pub wasm_size_bytes: usize,
    pub path: String,
}

struct LoadedPlugin {
    manifest: PluginManifest,
    wasm_path: PathBuf,
    manifest_path: PathBuf,
    wasm_size_bytes: usize,
    module: Module,
}

struct HostState {
    limits: StoreLimits,
}

/// Manages `.wasm` plugins loaded from `~/.wire/plugins/`.
#[derive(Clone)]
pub struct PluginManager {
    dir: PathBuf,
    engine: Engine,
    plugins: Arc<RwLock<HashMap<String, LoadedPlugin>>>,
}

impl PluginManager {
    /// Create a plugin manager pointing at `plugins_dir` and scan existing plugins.
    pub fn new(plugins_dir: PathBuf) -> Result<Self> {
        let mut cfg = Config::default();
        cfg.consume_fuel(true);
        let engine = Engine::new(&cfg);
        let mgr = Self {
            dir: plugins_dir,
            engine,
            plugins: Arc::new(RwLock::new(HashMap::new())),
        };
        Ok(mgr)
    }

    /// Return the directory where plugins are stored.
    pub fn plugins_dir(&self) -> &Path {
        &self.dir
    }

    /// Scan `plugins_dir` for `<name>.wasm` + `<name>.json` pairs and reload them.
    pub async fn reload(&self) -> Result<usize> {
        std::fs::create_dir_all(&self.dir)
            .with_context(|| format!("create plugins dir {}", self.dir.display()))?;

        let mut loaded = HashMap::new();
        for entry in std::fs::read_dir(&self.dir)
            .with_context(|| format!("read plugins dir {}", self.dir.display()))?
        {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("wasm") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let manifest_path = self.dir.join(format!("{stem}.json"));
            let manifest: PluginManifest = if manifest_path.exists() {
                let raw = std::fs::read_to_string(&manifest_path)
                    .with_context(|| format!("read manifest {}", manifest_path.display()))?;
                serde_json::from_str(&raw)
                    .with_context(|| format!("parse manifest {}", manifest_path.display()))?
            } else {
                PluginManifest {
                    name: stem.to_string(),
                    version: default_version(),
                    description: format!("Sandboxed WASM plugin `{stem}`"),
                    enabled: true,
                    fuel_limit: DEFAULT_FUEL_LIMIT,
                    max_memory_bytes: DEFAULT_MAX_MEMORY_BYTES,
                    input_schema: None,
                }
            };

            let bytes = std::fs::read(&path)
                .with_context(|| format!("read wasm module {}", path.display()))?;
            let module = match Module::new(&self.engine, &bytes) {
                Ok(m) => m,
                Err(err) => {
                    tracing::warn!(plugin = %manifest.name, error = %err, "skipping invalid WASM plugin");
                    continue;
                }
            };

            loaded.insert(
                manifest.name.clone(),
                LoadedPlugin {
                    wasm_size_bytes: bytes.len(),
                    manifest,
                    wasm_path: path,
                    manifest_path,
                    module,
                },
            );
        }

        let count = loaded.len();
        *self.plugins.write().await = loaded;
        Ok(count)
    }

    /// Install a `.wasm` file and sidecar `.json` manifest into the plugins directory.
    pub async fn install(&self, wasm_src: &Path, manifest_src: &Path) -> Result<PluginInfo> {
        std::fs::create_dir_all(&self.dir)?;
        let raw_manifest = std::fs::read_to_string(manifest_src)
            .with_context(|| format!("read manifest {}", manifest_src.display()))?;
        let manifest: PluginManifest = serde_json::from_str(&raw_manifest)
            .with_context(|| format!("parse manifest {}", manifest_src.display()))?;
        let bytes = std::fs::read(wasm_src)
            .with_context(|| format!("read wasm {}", wasm_src.display()))?;

        // Validate module before copying.
        let module = Module::new(&self.engine, &bytes)
            .context("validate WASM bytecode before install")?;

        let safe_name: String = manifest
            .name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if safe_name.is_empty() {
            bail!("plugin name must contain ASCII alphanumeric characters");
        }

        let dst_wasm = self.dir.join(format!("{safe_name}.wasm"));
        let dst_json = self.dir.join(format!("{safe_name}.json"));
        std::fs::write(&dst_wasm, &bytes)?;
        std::fs::write(&dst_json, serde_json::to_string_pretty(&manifest)?)?;

        let info = to_info(&manifest, bytes.len(), &dst_wasm);
        self.plugins.write().await.insert(
            manifest.name.clone(),
            LoadedPlugin {
                manifest,
                wasm_path: dst_wasm,
                manifest_path: dst_json,
                wasm_size_bytes: bytes.len(),
                module,
            },
        );
        Ok(info)
    }

    /// List all loaded plugins sorted by name.
    pub async fn list(&self) -> Vec<PluginInfo> {
        let map = self.plugins.read().await;
        let mut out: Vec<PluginInfo> = map
            .values()
            .map(|p| to_info(&p.manifest, p.wasm_size_bytes, &p.wasm_path))
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// Toggle a plugin's enabled flag and persist its sidecar manifest.
    pub async fn toggle(&self, name: &str) -> Result<Option<PluginInfo>> {
        let mut map = self.plugins.write().await;
        let Some(plugin) = map.get_mut(name) else {
            return Ok(None);
        };
        plugin.manifest.enabled = !plugin.manifest.enabled;
        let serialized = serde_json::to_string_pretty(&plugin.manifest)?;
        std::fs::write(&plugin.manifest_path, serialized)?;
        Ok(Some(to_info(
            &plugin.manifest,
            plugin.wasm_size_bytes,
            &plugin.wasm_path,
        )))
    }

    /// Remove a plugin from memory and delete its files from disk.
    pub async fn remove(&self, name: &str) -> Result<bool> {
        let removed = self.plugins.write().await.remove(name);
        let Some(plugin) = removed else {
            return Ok(false);
        };
        let _ = std::fs::remove_file(&plugin.wasm_path);
        let _ = std::fs::remove_file(&plugin.manifest_path);
        Ok(true)
    }

    /// Return MCP tool definitions for every currently enabled plugin.
    pub async fn mcp_tool_definitions(&self) -> Vec<Value> {
        let map = self.plugins.read().await;
        let mut defs = Vec::new();
        for p in map.values().filter(|p| p.manifest.enabled) {
            let schema = p.manifest.input_schema.clone().unwrap_or_else(|| {
                serde_json::json!({
                    "type": "object",
                    "additionalProperties": true
                })
            });
            defs.push(serde_json::json!({
                "name": format!("wasm_{}", p.manifest.name),
                "description": format!("[WASM Plugin v{}] {}", p.manifest.version, p.manifest.description),
                "inputSchema": schema
            }));
        }
        defs.sort_by(|a, b| {
            a["name"]
                .as_str()
                .unwrap_or("")
                .cmp(b["name"].as_str().unwrap_or(""))
        });
        defs
    }

    /// Check whether a tool name maps to a loaded enabled plugin.
    pub async fn has_enabled_tool(&self, tool_name: &str) -> bool {
        let Some(plugin_name) = tool_name.strip_prefix("wasm_") else {
            return false;
        };
        self.plugins
            .read()
            .await
            .get(plugin_name)
            .map(|p| p.manifest.enabled)
            .unwrap_or(false)
    }

    /// Execute a plugin tool via the JSON-in/JSON-out ABI:
    /// - `memory` export
    /// - `wire_alloc(size: i32) -> i32`
    /// - `wire_call(ptr: i32, len: i32) -> i64` (high 32 bits = out ptr, low 32 bits = out len)
    pub async fn call_plugin_tool(&self, tool_name: &str, args: &Value) -> Result<Value> {
        let plugin_name = tool_name
            .strip_prefix("wasm_")
            .unwrap_or(tool_name);
        let (module, fuel_limit, max_mem) = {
            let map = self.plugins.read().await;
            let plugin = map
                .get(plugin_name)
                .with_context(|| format!("WASM plugin `{plugin_name}` not found"))?;
            if !plugin.manifest.enabled {
                bail!("WASM plugin `{plugin_name}` is disabled");
            }
            (
                plugin.module.clone(),
                plugin.manifest.fuel_limit,
                plugin.manifest.max_memory_bytes,
            )
        };

        let engine = self.engine.clone();
        let input_bytes = serde_json::to_vec(args)?;
        tokio::task::spawn_blocking(move || {
            execute_module(&engine, &module, &input_bytes, fuel_limit, max_mem)
        })
        .await
        .context("WASM plugin worker panicked")?
    }
}

fn execute_module(
    engine: &Engine,
    module: &Module,
    input: &[u8],
    fuel_limit: u64,
    max_memory_bytes: usize,
) -> Result<Value> {
    let limits = StoreLimitsBuilder::new()
        .memory_size(max_memory_bytes)
        .instances(2)
        .build();
    let mut store = Store::new(engine, HostState { limits });
    store.limiter(|state| &mut state.limits);
    store
        .set_fuel(fuel_limit)
        .context("configure WASM fuel budget")?;

    let linker = Linker::new(engine);
    let instance = linker
        .instantiate(&mut store, module)
        .context("instantiate WASM plugin")?
        .start(&mut store)
        .context("start WASM plugin")?;

    let memory = instance
        .get_memory(&store, "memory")
        .context("WASM plugin must export `memory`")?;
    let alloc = instance
        .get_typed_func::<i32, i32>(&store, "wire_alloc")
        .context("WASM plugin must export `wire_alloc(i32) -> i32`")?;
    let call = instance
        .get_typed_func::<(i32, i32), i64>(&store, "wire_call")
        .context("WASM plugin must export `wire_call(i32, i32) -> i64`")?;

    let in_len: i32 = input
        .len()
        .try_into()
        .context("WASM input payload too large")?;
    let in_ptr = alloc
        .call(&mut store, in_len)
        .context("call wire_alloc (check fuel/memory limits)")?;
    if in_ptr < 0 {
        bail!("wire_alloc returned negative pointer {in_ptr}");
    }
    memory
        .write(&mut store, in_ptr as usize, input)
        .context("write JSON input into WASM memory")?;

    let packed = call
        .call(&mut store, (in_ptr, in_len))
        .context("call wire_call (check fuel/memory limits)")?;
    let out_ptr = ((packed as u64) >> 32) as usize;
    let out_len = ((packed as u64) & 0xffff_ffff) as usize;
    if out_len > max_memory_bytes {
        bail!("WASM plugin output exceeds memory cap");
    }
    let mut out_buf = vec![0u8; out_len];
    memory
        .read(&store, out_ptr, &mut out_buf)
        .context("read JSON output from WASM memory")?;
    let value: Value = serde_json::from_slice(&out_buf)
        .context("WASM plugin returned invalid JSON")?;
    Ok(value)
}

fn to_info(manifest: &PluginManifest, wasm_size_bytes: usize, path: &Path) -> PluginInfo {
    PluginInfo {
        name: manifest.name.clone(),
        tool_name: format!("wasm_{}", manifest.name),
        version: manifest.version.clone(),
        description: manifest.description.clone(),
        enabled: manifest.enabled,
        fuel_limit: manifest.fuel_limit,
        max_memory_bytes: manifest.max_memory_bytes,
        wasm_size_bytes,
        path: path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal hand-assembled valid WASM module:
    /// - exports `memory` (1 page)
    /// - exports `wire_alloc(size: i32) -> i32` returning `0`
    /// - exports `wire_call(ptr: i32, len: i32) -> i64` packing `(ptr << 32) | len` (echo)
    const ECHO_WASM: &[u8] = &[
        0x00, 0x61, 0x73, 0x6d, // magic "\0asm"
        0x01, 0x00, 0x00, 0x00, // version 1
        // Type section (id=1, size=12)
        0x01, 0x0c, 0x02,
        0x60, 0x01, 0x7f, 0x01, 0x7f, // (i32)->i32
        0x60, 0x02, 0x7f, 0x7f, 0x01, 0x7e, // (i32,i32)->i64
        // Function section (id=3, size=3)
        0x03, 0x03, 0x02, 0x00, 0x01,
        // Memory section (id=5, size=3)
        0x05, 0x03, 0x01, 0x00, 0x01,
        // Export section (id=7, size=35)
        0x07, 0x23, 0x03,
        0x06, b'm', b'e', b'm', b'o', b'r', b'y', 0x02, 0x00,
        0x0a, b'w', b'i', b'r', b'e', b'_', b'a', b'l', b'l', b'o', b'c', 0x00, 0x00,
        0x09, b'w', b'i', b'r', b'e', b'_', b'c', b'a', b'l', b'l', 0x00, 0x01,
        // Code section (id=10, size=19)
        0x0a, 0x13, 0x02,
        // func 0: wire_alloc -> i32.const 0; end
        0x04, 0x00, 0x41, 0x00, 0x0b,
        // func 1: wire_call -> ((ptr as u64) << 32) | (len as u64)
        0x0c, 0x00,
        0x20, 0x00, // local.get 0
        0xad,       // i64.extend_i32_u
        0x42, 0x20, // i64.const 32
        0x86,       // i64.shl
        0x20, 0x01, // local.get 1
        0xad,       // i64.extend_i32_u
        0x84,       // i64.or
        0x0b,       // end
    ];

    #[tokio::test]
    async fn loads_executes_and_meters_fuel_for_wasm_plugin() {
        let tmp = tempfile::tempdir().expect("tempdir");
        std::fs::write(tmp.path().join("echo.wasm"), ECHO_WASM).expect("write wasm");
        std::fs::write(
            tmp.path().join("echo.json"),
            serde_json::to_string_pretty(&serde_json::json!({
                "name": "echo",
                "version": "1.0.0",
                "description": "Echo JSON payload",
                "enabled": true,
                "fuel_limit": 10000,
                "max_memory_bytes": 1048576
            }))
            .unwrap(),
        )
        .expect("write manifest");

        let mgr = PluginManager::new(tmp.path().to_path_buf()).expect("create mgr");
        assert_eq!(mgr.reload().await.expect("reload"), 1);
        assert!(mgr.has_enabled_tool("wasm_echo").await);

        let payload = serde_json::json!({ "hello": "wire", "n": 42 });
        let out = mgr.call_plugin_tool("wasm_echo", &payload).await.expect("exec");
        assert_eq!(out, payload);

        // Fuel exhaustion enforcement
        let low_fuel_manifest = serde_json::json!({
            "name": "tiny",
            "version": "1.0.0",
            "description": "Exhausts fuel",
            "enabled": true,
            "fuel_limit": 1,
            "max_memory_bytes": 1048576
        });
        std::fs::write(tmp.path().join("tiny.wasm"), ECHO_WASM).expect("write tiny wasm");
        std::fs::write(
            tmp.path().join("tiny.json"),
            serde_json::to_string_pretty(&low_fuel_manifest).unwrap(),
        )
        .expect("write tiny manifest");
        mgr.reload().await.expect("reload tiny");
        assert!(mgr.call_plugin_tool("wasm_tiny", &payload).await.is_err());

        // Toggle off hides tool
        let toggled = mgr.toggle("echo").await.expect("toggle").expect("exists");
        assert!(!toggled.enabled);
        assert!(!mgr.has_enabled_tool("wasm_echo").await);
    }
}
