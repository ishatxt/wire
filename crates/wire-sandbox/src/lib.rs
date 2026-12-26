//! Cross-platform OS-native sandboxing for `wire` child processes.
//!
//! - Linux: Landlock LSM (filesystem scoping) + `RLIMIT_AS` / `RLIMIT_CPU`
//! - Windows: Job Objects (`KILL_ON_JOB_CLOSE` + process memory limit)
//! - macOS: process group isolation + `RLIMIT_CPU`
//! - Graceful degradation on older kernels or restricted containers.

pub mod sandbox;

pub use sandbox::{
    apply_pre_exec_sandbox, attach_child_sandbox, detect_capabilities, SandboxCapabilities,
    SandboxConfig, SandboxReport, DEFAULT_MAX_CPU_SECS, DEFAULT_MAX_MEMORY_BYTES,
};
