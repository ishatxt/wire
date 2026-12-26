use crate::config::SensitiveMode;
use crate::jail::normalize_display;
use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;
use thiserror::Error;

const SENSITIVE_BASENAMES: &[&str] = &[
    "id_rsa",
    "id_ed25519",
    "id_dsa",
    "id_ecdsa",
    "credentials.json",
    "secrets.json",
    "service-account.json",
    "master.key",
    ".netrc",
    ".npmrc",
    ".pypirc",
];

const SENSITIVE_EXTENSIONS: &[&str] =
    &["pem", "key", "p12", "pfx", "keystore", "jks", "ppk", "kdbx"];

const SENSITIVE_SEGMENTS: &[&str] = &[".ssh", ".gnupg"];

const SENSITIVE_SUBSTRINGS: &[&str] = &[
    ".aws/credentials",
    ".docker/config.json",
    ".git/config",
    ".kube/config",
];

#[derive(Debug, Error)]
pub enum SecretError {
    #[error("access blocked in strict mode for sensitive path: {0}")]
    BlockedPath(String),
}

/// Returns true when `path` targets a sensitive secret file in `Strict` mode.
pub fn is_sensitive_path(path: &str, mode: SensitiveMode) -> bool {
    if mode == SensitiveMode::Off {
        return false;
    }

    let normalized = normalize_display(path).to_lowercase();
    let base = normalized.rsplit('/').next().unwrap_or(&normalized);

    if base == ".env" || base.starts_with(".env.") {
        return true;
    }
    if SENSITIVE_BASENAMES.contains(&base) {
        return true;
    }
    if let Some(ext) = Path::new(base).extension().and_then(|s| s.to_str()) {
        if SENSITIVE_EXTENSIONS.contains(&ext) {
            return true;
        }
    }
    if normalized
        .split('/')
        .any(|seg| SENSITIVE_SEGMENTS.contains(&seg))
    {
        return true;
    }
    SENSITIVE_SUBSTRINGS.iter().any(|p| normalized.contains(p))
}

/// Returns an error if `path` is blocked under `mode`.
pub fn check_path_access(path: &str, mode: SensitiveMode) -> Result<(), SecretError> {
    if is_sensitive_path(path, mode) {
        return Err(SecretError::BlockedPath(path.to_string()));
    }
    Ok(())
}

/// Returns true if an environment variable name commonly holds secret material.
pub fn is_sensitive_env_key(key: &str) -> bool {
    let upper = key.trim().to_ascii_uppercase();
    const MARKERS: &[&str] = &[
        "SECRET",
        "TOKEN",
        "PASSWORD",
        "PASSWD",
        "API_KEY",
        "PRIVATE_KEY",
        "ACCESS_KEY",
        "AUTH_KEY",
        "CREDENTIAL",
        "DATABASE_URL",
    ];
    MARKERS.iter().any(|m| upper.contains(m))
}

struct RedactRules {
    private_key_block: Regex,
    env_assignment: Regex,
    token_prefix: Regex,
}

fn redact_rules() -> &'static RedactRules {
    static RULES: OnceLock<RedactRules> = OnceLock::new();
    RULES.get_or_init(|| RedactRules {
        private_key_block: Regex::new(
            r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
        )
        .expect("valid private key regex"),
        env_assignment: Regex::new(
            r"(?m)^([ \t]*(?:export[ \t]+)?[A-Z0-9_]*(?:SECRET|TOKEN|PASSWORD|PASSWD|API_KEY|PRIVATE_KEY|ACCESS_KEY|AUTH_KEY|CREDENTIAL|DATABASE_URL)[A-Z0-9_]*[ \t]*=[ \t]*).+$",
        )
        .expect("valid env assignment regex"),
        token_prefix: Regex::new(
            r"\b(?:ghp_[A-Za-z0-9]{20,}|gho_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|AKIA[0-9A-Z]{16}|xox[baprs]-[A-Za-z0-9-]{10,}|sk-[A-Za-z0-9_-]{20,})\b",
        )
        .expect("valid token prefix regex"),
    })
}

/// Redact private key blocks, secret env variable values, and common API tokens in `Strict` mode.
pub fn redact_secrets(input: &str, mode: SensitiveMode) -> String {
    if mode == SensitiveMode::Off || input.is_empty() {
        return input.to_string();
    }

    let rules = redact_rules();
    let step1 = rules
        .private_key_block
        .replace_all(input, "[REDACTED PRIVATE KEY]");
    let step2 = rules.env_assignment.replace_all(&step1, "${1}[REDACTED]");
    rules
        .token_prefix
        .replace_all(&step2, "[REDACTED]")
        .into_owned()
}

/// Safely truncate a UTF-8 string slice at or below `max_bytes` without splitting a char.
pub fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_env_keys_and_ssh_in_strict_mode() {
        assert!(is_sensitive_path(".env", SensitiveMode::Strict));
        assert!(is_sensitive_path(".env.local", SensitiveMode::Strict));
        assert!(is_sensitive_path(".env.production", SensitiveMode::Strict));
        assert!(is_sensitive_path("apps/api/.env", SensitiveMode::Strict));
        assert!(is_sensitive_path("certs/server.pem", SensitiveMode::Strict));
        assert!(is_sensitive_path("tls/private.key", SensitiveMode::Strict));
        assert!(is_sensitive_path("id_rsa", SensitiveMode::Strict));
        assert!(is_sensitive_path(".ssh/config", SensitiveMode::Strict));
        assert!(is_sensitive_path(
            "/home/user/.ssh/authorized_keys",
            SensitiveMode::Strict
        ));
        assert!(check_path_access(".env", SensitiveMode::Strict).is_err());
    }

    #[test]
    fn allows_regular_source_files_and_off_mode() {
        assert!(!is_sensitive_path("src/main.rs", SensitiveMode::Strict));
        assert!(!is_sensitive_path("README.md", SensitiveMode::Strict));
        assert!(!is_sensitive_path("environment.rs", SensitiveMode::Strict));
        assert!(!is_sensitive_path("Cargo.toml", SensitiveMode::Strict));
        assert!(!is_sensitive_path(".env", SensitiveMode::Off));
        assert!(check_path_access(".env", SensitiveMode::Off).is_ok());
    }

    #[test]
    fn redacts_secret_env_vars_and_private_keys() {
        let sample = concat!(
            "APP_NAME=wire\n",
            "MY_API_KEY=demo_secret_value_12345\n",
            "export DB_PASSWORD=hunter2-example\n",
            "-----BEGIN RSA PRIVATE KEY-----\n",
            "FAKEKEYMATERIAL\n",
            "-----END RSA PRIVATE KEY-----\n",
        );

        let out = redact_secrets(sample, SensitiveMode::Strict);
        assert!(out.contains("APP_NAME=wire"));
        assert!(out.contains("MY_API_KEY=[REDACTED]"));
        assert!(out.contains("export DB_PASSWORD=[REDACTED]"));
        assert!(out.contains("[REDACTED PRIVATE KEY]"));
        assert!(!out.contains("demo_secret_value_12345"));
        assert!(!out.contains("hunter2-example"));
        assert!(!out.contains("FAKEKEYMATERIAL"));
    }

    #[test]
    fn sensitive_env_key_detection() {
        assert!(is_sensitive_env_key("OPENAI_API_KEY"));
        assert!(is_sensitive_env_key("jwt_secret"));
        assert!(is_sensitive_env_key("DATABASE_URL"));
        assert!(!is_sensitive_env_key("PATH"));
        assert!(!is_sensitive_env_key("RUST_LOG"));
    }

    #[test]
    fn truncate_utf8_respects_char_boundaries() {
        let s = "abc🚀def";
        assert_eq!(truncate_utf8(s, 5), "abc");
        assert_eq!(truncate_utf8(s, 7), "abc🚀");
        assert_eq!(truncate_utf8(s, 100), s);
    }
}
