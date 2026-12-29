pub mod config;
pub mod delta;
pub mod events;
pub mod guard;
pub mod jail;
pub mod notify;
pub mod redact;
pub mod undo;

pub use config::{
    default_config_dir, default_config_path, is_valid_slug, load_config, save_config, ConfigError,
    GuardMode, NotifyConfig, RouteConfig, SensitiveMode, TunnelConfig, TunnelMode, WireConfig,
    DEFAULT_ADMIN_PORT, DEFAULT_BIND, DEFAULT_FILE_READ_LINE_LIMIT, DEFAULT_FILE_WRITE_LINE_LIMIT,
    DEFAULT_MAX_DIR_DEPTH, DEFAULT_MAX_DIR_ENTRIES, DEFAULT_MAX_READ_BYTES, DEFAULT_MCP_PORT,
    DEFAULT_QUIC_PORT,
};
pub use delta::{DeltaCache, DeltaResult, DeltaStats, DEFAULT_DELTA_CAPACITY};
pub use events::{AuditEvent, EventBus, PendingApprovalView, WireEvent, MAX_AUDIT_EVENTS};
pub use guard::{GuardController, DEFAULT_APPROVAL_TIMEOUT_SECS};
pub use jail::{normalize_display, normalize_lexical, relative_display, AccessScope, JailError};
pub use notify::{
    build_webhook_payload, detect_webhook_kind, mask_webhook_url, validate_webhook_url,
    AlertMessage, WebhookKind,
};
pub use redact::{
    check_path_access, is_sensitive_env_key, is_sensitive_path, redact_secrets, truncate_utf8,
    SecretError,
};
pub use undo::{sha256_hex, UndoError, UndoSnapshot, UndoSnapshotSummary, UndoStore};
