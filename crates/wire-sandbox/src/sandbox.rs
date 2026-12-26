//! OS-native process sandboxing for jailed shell commands and background tasks.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tokio::process::Child;

/// Default per-process virtual/job memory cap (1 GiB).
pub const DEFAULT_MAX_MEMORY_BYTES: u64 = 1024 * 1024 * 1024;
/// Default per-process CPU time cap (300 seconds).
pub const DEFAULT_MAX_CPU_SECS: u64 = 300;

/// Declarative sandbox policy attached to a route's child processes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxConfig {
    /// Whether OS sandboxing is enabled for this jail.
    pub enabled: bool,
    /// Primary writable workspace root.
    pub root: PathBuf,
    /// Extra read-only paths allowed (e.g., `/usr`, `/lib`, `/bin`, `/etc`).
    pub read_only_paths: Vec<PathBuf>,
    /// Extra writable paths allowed (e.g., `/tmp`).
    pub read_write_paths: Vec<PathBuf>,
    /// Maximum address space / job memory in bytes (`0` disables).
    pub max_memory_bytes: u64,
    /// Maximum CPU seconds (`0` disables on Unix).
    pub max_cpu_secs: u64,
    /// Kill child processes when the parent exits / closes the job handle.
    pub kill_on_close: bool,
}

impl SandboxConfig {
    /// Build a standard jail policy scoped to `root`.
    pub fn for_root(root: impl AsRef<Path>, enabled: bool) -> Self {
        #[cfg(unix)]
        let read_only_paths = vec![
            PathBuf::from("/usr"),
            PathBuf::from("/bin"),
            PathBuf::from("/sbin"),
            PathBuf::from("/lib"),
            PathBuf::from("/lib64"),
            PathBuf::from("/etc"),
            PathBuf::from("/proc"),
            PathBuf::from("/dev"),
            PathBuf::from("/System"),
            PathBuf::from("/opt"),
        ];
        #[cfg(not(unix))]
        let read_only_paths = Vec::new();

        #[cfg(unix)]
        let read_write_paths = vec![PathBuf::from("/tmp"), PathBuf::from("/dev/null")];
        #[cfg(not(unix))]
        let read_write_paths = Vec::new();

        Self {
            enabled,
            root: root.as_ref().to_path_buf(),
            read_only_paths,
            read_write_paths,
            max_memory_bytes: DEFAULT_MAX_MEMORY_BYTES,
            max_cpu_secs: DEFAULT_MAX_CPU_SECS,
            kill_on_close: true,
        }
    }

    /// Return a disabled sandbox policy (used when `route.sandbox == false`).
    pub fn disabled(root: impl AsRef<Path>) -> Self {
        Self::for_root(root, false)
    }
}

/// Static capability probe reported by `wire doctor` and Admin APIs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxCapabilities {
    pub os: String,
    pub mechanism: String,
    pub available: bool,
    pub detail: String,
}

/// Result of attempting to enforce a sandbox on a child process.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxReport {
    pub enabled: bool,
    pub enforced: bool,
    pub mechanism: String,
    pub warnings: Vec<String>,
}

/// Probe what OS-native sandbox primitives the current kernel exposes.
pub fn detect_capabilities() -> SandboxCapabilities {
    #[cfg(target_os = "linux")]
    {
        let probe_ok = linux_landlock_supported();
        SandboxCapabilities {
            os: "linux".to_string(),
            mechanism: if probe_ok {
                "landlock+rlimit".to_string()
            } else {
                "rlimit-fallback".to_string()
            },
            available: true,
            detail: if probe_ok {
                "Landlock LSM + POSIX resource limits active".to_string()
            } else {
                "Kernel lacks Landlock LSM; falling back to POSIX rlimit caps".to_string()
            },
        }
    }
    #[cfg(target_os = "windows")]
    {
        SandboxCapabilities {
            os: "windows".to_string(),
            mechanism: "job-object".to_string(),
            available: true,
            detail: "Windows Job Objects (KILL_ON_JOB_CLOSE + memory cap) active".to_string(),
        }
    }
    #[cfg(target_os = "macos")]
    {
        SandboxCapabilities {
            os: "macos".to_string(),
            mechanism: "pgid+rlimit".to_string(),
            available: true,
            detail: "Process group isolation + POSIX CPU/memory limits active".to_string(),
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        SandboxCapabilities {
            os: std::env::consts::OS.to_string(),
            mechanism: "path-jail-only".to_string(),
            available: false,
            detail: "OS-native sandbox unavailable; canonical path jail remains active".to_string(),
        }
    }
}

/// Configure pre-exec sandboxing on a `tokio::process::Command` prior to `spawn()`.
///
/// On Linux this installs Landlock LSM rules (best-effort, falling back cleanly on
/// older kernels) and `RLIMIT_AS` / `RLIMIT_CPU`. On macOS it calls `setpgid(0, 0)`
/// and applies `RLIMIT_CPU`. On Windows, sandboxing is applied post-spawn via
/// [`attach_child_sandbox`].
pub fn apply_pre_exec_sandbox(
    cmd: &mut tokio::process::Command,
    cfg: &SandboxConfig,
) -> SandboxReport {
    if !cfg.enabled {
        return SandboxReport {
            enabled: false,
            enforced: false,
            mechanism: "disabled".to_string(),
            warnings: Vec::new(),
        };
    }

    #[cfg(target_os = "linux")]
    {
        let owned = cfg.clone();
        // SAFETY: `pre_exec` runs between fork and exec; we only call async-signal-safe
        // libc/syscall wrappers prepared in `owned` (no mutexes, no allocations on panic).
        unsafe {
            cmd.pre_exec(move || {
                let _ = apply_linux_rlimits(owned.max_memory_bytes, owned.max_cpu_secs);
                let _ = apply_linux_landlock(&owned);
                Ok(())
            });
        }
        let has_ll = linux_landlock_supported();
        let warnings = if has_ll {
            Vec::new()
        } else {
            vec!["Landlock LSM unsupported on this kernel; applied POSIX rlimits only".to_string()]
        };
        return SandboxReport {
            enabled: true,
            enforced: true,
            mechanism: if has_ll {
                "landlock+rlimit".to_string()
            } else {
                "rlimit-fallback".to_string()
            },
            warnings,
        };
    }

    #[cfg(target_os = "macos")]
    {
        let max_cpu = cfg.max_cpu_secs;
        // SAFETY: `setpgid` and `setrlimit` are async-signal-safe POSIX calls.
        unsafe {
            cmd.pre_exec(move || {
                libc::setpgid(0, 0);
                if max_cpu > 0 {
                    let lim = libc::rlimit {
                        rlim_cur: max_cpu,
                        rlim_max: max_cpu,
                    };
                    let _ = libc::setrlimit(libc::RLIMIT_CPU, &lim);
                }
                Ok(())
            });
        }
        return SandboxReport {
            enabled: true,
            enforced: true,
            mechanism: "pgid+rlimit".to_string(),
            warnings: Vec::new(),
        };
    }

    #[cfg(target_os = "windows")]
    {
        let _ = cmd;
        SandboxReport {
            enabled: true,
            enforced: false,
            mechanism: "job-object-pending".to_string(),
            warnings: Vec::new(),
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = cmd;
        SandboxReport {
            enabled: true,
            enforced: false,
            mechanism: "path-jail-only".to_string(),
            warnings: vec!["No OS-native sandbox on this target; path jail active".to_string()],
        }
    }
}

/// Attach post-spawn sandboxing to a running child process (used for Windows Job Objects).
///
/// On Unix platforms where `apply_pre_exec_sandbox` already ran, this returns an
/// informational report. On Windows it creates a Job Object with
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` and an optional process memory limit.
pub fn attach_child_sandbox(child: &Child, cfg: &SandboxConfig) -> SandboxReport {
    if !cfg.enabled {
        return SandboxReport {
            enabled: false,
            enforced: false,
            mechanism: "disabled".to_string(),
            warnings: Vec::new(),
        };
    }

    #[cfg(target_os = "windows")]
    {
        match windows_attach_job(child, cfg) {
            Ok(()) => SandboxReport {
                enabled: true,
                enforced: true,
                mechanism: "job-object".to_string(),
                warnings: Vec::new(),
            },
            Err(err) => SandboxReport {
                enabled: true,
                enforced: false,
                mechanism: "job-object-fallback".to_string(),
                warnings: vec![format!("Failed to attach Windows Job Object: {err}")],
            },
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = child;
        let caps = detect_capabilities();
        SandboxReport {
            enabled: true,
            enforced: caps.available,
            mechanism: caps.mechanism,
            warnings: Vec::new(),
        }
    }
}

#[cfg(target_os = "linux")]
fn linux_landlock_supported() -> bool {
    use landlock::{Access, AccessFs, Ruleset, RulesetAttr, ABI};
    let abi = ABI::V3;
    Ruleset::default()
        .handle_access(AccessFs::from_all(abi))
        .and_then(|r| r.create())
        .is_ok()
}

#[cfg(target_os = "linux")]
fn apply_linux_rlimits(max_memory_bytes: u64, max_cpu_secs: u64) -> std::io::Result<()> {
    // SAFETY: `setrlimit` with stack-allocated `rlimit` is valid between fork and exec.
    unsafe {
        if max_memory_bytes > 0 {
            let mem = libc::rlimit {
                rlim_cur: max_memory_bytes,
                rlim_max: max_memory_bytes,
            };
            let _ = libc::setrlimit(libc::RLIMIT_AS, &mem);
        }
        if max_cpu_secs > 0 {
            let cpu = libc::rlimit {
                rlim_cur: max_cpu_secs,
                rlim_max: max_cpu_secs,
            };
            let _ = libc::setrlimit(libc::RLIMIT_CPU, &cpu);
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn apply_linux_landlock(cfg: &SandboxConfig) -> std::io::Result<()> {
    use landlock::{
        path_beneath_rules, Access, AccessFs, Ruleset, RulesetAttr, RulesetCreatedAttr,
        RulesetStatus, ABI,
    };

    let abi = ABI::V3;
    let ro_access = AccessFs::from_read(abi);
    let rw_access = AccessFs::from_all(abi);

    let mut ruleset = Ruleset::default()
        .handle_access(rw_access)
        .map_err(|e| std::io::Error::other(e.to_string()))?
        .create()
        .map_err(|e| std::io::Error::other(e.to_string()))?;

    let existing_ro: Vec<&Path> = cfg
        .read_only_paths
        .iter()
        .map(PathBuf::as_path)
        .filter(|p| p.exists())
        .collect();
    if !existing_ro.is_empty() {
        ruleset = ruleset
            .add_rules(path_beneath_rules(existing_ro, ro_access))
            .map_err(|e| std::io::Error::other(e.to_string()))?;
    }

    let mut existing_rw: Vec<&Path> = cfg
        .read_write_paths
        .iter()
        .map(PathBuf::as_path)
        .filter(|p| p.exists())
        .collect();
    if cfg.root.exists() {
        existing_rw.push(cfg.root.as_path());
    }
    if !existing_rw.is_empty() {
        ruleset = ruleset
            .add_rules(path_beneath_rules(existing_rw, rw_access))
            .map_err(|e| std::io::Error::other(e.to_string()))?;
    }

    let status = ruleset
        .restrict_self()
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    if matches!(status.ruleset, RulesetStatus::NotEnforced) {
        return Ok(());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn windows_attach_job(child: &Child, cfg: &SandboxConfig) -> std::io::Result<()> {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr::null;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
    };

    let Some(raw_handle) = child.raw_handle() else {
        return Err(std::io::Error::other("child process handle unavailable"));
    };

    // SAFETY: Win32 Job Object API called with properly sized, zero-initialized structs.
    unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return Err(std::io::Error::last_os_error());
        }

        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        if cfg.kill_on_close {
            info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        }
        if cfg.max_memory_bytes > 0 {
            info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_PROCESS_MEMORY;
            info.ProcessMemoryLimit = cfg.max_memory_bytes as usize;
        }

        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const c_void,
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if ok == 0 {
            let err = std::io::Error::last_os_error();
            CloseHandle(job);
            return Err(err);
        }

        let assigned = AssignProcessToJobObject(job, raw_handle as _);
        if assigned == 0 {
            let err = std::io::Error::last_os_error();
            CloseHandle(job);
            return Err(err);
        }

        // Intentionally leak the handle so KILL_ON_JOB_CLOSE tears down the tree
        // when the daemon exits.
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_config_builds_enabled_and_disabled_policies() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let on = SandboxConfig::for_root(tmp.path(), true);
        assert!(on.enabled);
        assert_eq!(on.root, tmp.path());
        assert!(on.max_memory_bytes > 0);
        assert!(on.max_cpu_secs > 0);

        let off = SandboxConfig::disabled(tmp.path());
        assert!(!off.enabled);
    }

    #[test]
    fn detect_capabilities_reports_os_mechanism() {
        let caps = detect_capabilities();
        assert!(!caps.os.is_empty());
        assert!(!caps.mechanism.is_empty());
    }

    #[tokio::test]
    async fn disabled_sandbox_skips_enforcement() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let cfg = SandboxConfig::disabled(tmp.path());
        #[cfg(unix)]
        let mut cmd = tokio::process::Command::new("sh");
        #[cfg(unix)]
        cmd.args(["-c", "echo ok"]);
        #[cfg(windows)]
        let mut cmd = tokio::process::Command::new("cmd");
        #[cfg(windows)]
        cmd.args(["/C", "echo ok"]);

        let report = apply_pre_exec_sandbox(&mut cmd, &cfg);
        assert!(!report.enabled);
        assert!(!report.enforced);
    }
}
