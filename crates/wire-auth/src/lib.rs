pub mod vault;

use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use chrono::{DateTime, Duration, Utc};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;
use subtle::ConstantTimeEq;
use thiserror::Error;
use uuid::Uuid;
use vault::{
    decrypt_bytes, encrypt_bytes, load_or_create_master_key, write_secret_atomic, VaultError,
};
use wire_core::{default_config_dir, sha256_hex};

const BASE62: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const KEY_PREFIX: &str = "wire_";
const KEY_RANDOM_LEN: usize = 32;
const DISPLAY_PREFIX_LEN: usize = 11;

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("vault error: {0}")]
    Vault(#[from] VaultError),
    #[error("crypto error: {0}")]
    Crypto(String),
    #[error("invalid TTL '{0}': use never, 10m, 24h, 30d, etc.")]
    InvalidTtl(String),
    #[error("invalid scope '{0}': use '*' or 'd/<slug>'")]
    InvalidScope(String),
    #[error("API key not found: {0}")]
    NotFound(String),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiKeyRecord {
    pub id: String,
    pub label: String,
    pub key_prefix: String,
    pub key_hash: String,
    pub scope: String,
    pub created_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub revoked: bool,
}

impl ApiKeyRecord {
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|exp| exp <= now)
    }

    pub fn is_active(&self, now: DateTime<Utc>) -> bool {
        !self.revoked && !self.is_expired(now)
    }
}

/// Safe public view of an API key (never includes the Argon2id hash or plaintext).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiKeyView {
    pub id: String,
    pub label: String,
    pub key_prefix: String,
    pub scope: String,
    pub created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked: bool,
    pub expired: bool,
    pub active: bool,
}

impl From<&ApiKeyRecord> for ApiKeyView {
    fn from(r: &ApiKeyRecord) -> Self {
        let now = Utc::now();
        let expired = r.is_expired(now);
        Self {
            id: r.id.clone(),
            label: r.label.clone(),
            key_prefix: r.key_prefix.clone(),
            scope: r.scope.clone(),
            created_at: r.created_at,
            expires_at: r.expires_at,
            revoked: r.revoked,
            expired,
            active: !r.revoked && !expired,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatedApiKey {
    /// Shown once upon creation; never persisted in plaintext.
    pub key: String,
    pub record: ApiKeyView,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct VaultData {
    #[serde(default)]
    keys: Vec<ApiKeyRecord>,
    #[serde(default)]
    secrets: BTreeMap<String, String>,
}

pub const SECRET_CF_TOKEN: &str = "tunnel_cloudflare_token";
pub const SECRET_NGROK_TOKEN: &str = "tunnel_ngrok_token";
pub const SECRET_WEBHOOK_URL: &str = "notify_webhook_url";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedKey {
    pub id: String,
    pub label: String,
    pub scope: String,
}

pub struct AuthStore {
    master_key: [u8; 32],
    vault_path: PathBuf,
    data: RwLock<VaultData>,
    /// In-memory cache mapping `SHA-256(token)` -> `key_id` for sub-millisecond hot-path auth.
    token_cache: RwLock<HashMap<String, String>>,
    panic_lock: AtomicBool,
}

impl AuthStore {
    pub fn open_default() -> Result<Self, AuthError> {
        let dir = default_config_dir();
        Self::open(&dir.join("master.key"), &dir.join("vault.enc"))
    }

    pub fn open(master_key_path: &Path, vault_path: &Path) -> Result<Self, AuthError> {
        let master_key = load_or_create_master_key(master_key_path)?;
        let data = if vault_path.exists() {
            let blob = fs::read(vault_path)?;
            let plain = decrypt_bytes(&master_key, &blob)?;
            serde_json::from_slice(&plain)?
        } else {
            VaultData::default()
        };

        Ok(Self {
            master_key,
            vault_path: vault_path.to_path_buf(),
            data: RwLock::new(data),
            token_cache: RwLock::new(HashMap::new()),
            panic_lock: AtomicBool::new(false),
        })
    }

    pub fn is_panic(&self) -> bool {
        self.panic_lock.load(Ordering::Acquire)
    }

    pub fn set_panic(&self, locked: bool) {
        self.panic_lock.store(locked, Ordering::Release);
    }

    pub fn create_key(
        &self,
        label: &str,
        scope: &str,
        ttl: &str,
    ) -> Result<CreatedApiKey, AuthError> {
        let normalized_scope = normalize_scope(scope)?;
        let expires_at = parse_ttl(ttl, Utc::now())?;
        let trimmed_label = label.trim();
        let final_label = if trimmed_label.is_empty() {
            "default"
        } else {
            trimmed_label
        };

        let plaintext = generate_api_key();
        let prefix = plaintext
            .chars()
            .take(DISPLAY_PREFIX_LEN)
            .collect::<String>();
        let key_hash = hash_api_key(&plaintext)?;

        let record = ApiKeyRecord {
            id: Uuid::new_v4().to_string(),
            label: final_label.to_string(),
            key_prefix: prefix,
            key_hash,
            scope: normalized_scope,
            created_at: Utc::now(),
            expires_at,
            revoked: false,
        };

        let view = ApiKeyView::from(&record);
        let digest = sha256_hex(plaintext.as_bytes());
        let id_clone = record.id.clone();

        {
            let mut guard = match self.data.write() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.keys.push(record);
            self.persist_locked(&guard)?;
        }

        if let Ok(mut cache) = self.token_cache.write() {
            cache.insert(digest, id_clone);
        }

        Ok(CreatedApiKey {
            key: plaintext,
            record: view,
        })
    }

    pub fn list_keys(&self) -> Vec<ApiKeyView> {
        let guard = match self.data.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let mut views: Vec<ApiKeyView> = guard.keys.iter().map(ApiKeyView::from).collect();
        views.sort_by_key(|a| std::cmp::Reverse(a.created_at));
        views
    }

    pub fn active_key_count(&self) -> usize {
        let now = Utc::now();
        let guard = match self.data.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.keys.iter().filter(|k| k.is_active(now)).count()
    }

    pub fn revoke_key(&self, id: &str) -> Result<ApiKeyView, AuthError> {
        let view = {
            let mut guard = match self.data.write() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let Some(record) = guard.keys.iter_mut().find(|k| k.id == id) else {
                return Err(AuthError::NotFound(id.to_string()));
            };
            record.revoked = true;
            let view = ApiKeyView::from(&*record);
            self.persist_locked(&guard)?;
            view
        };

        if let Ok(mut cache) = self.token_cache.write() {
            cache.retain(|_, cached_id| cached_id != id);
        }

        Ok(view)
    }

    pub fn set_secret(&self, name: &str, value: &str) -> Result<(), AuthError> {
        let trimmed = value.trim();
        let mut guard = match self.data.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if trimmed.is_empty() {
            guard.secrets.remove(name);
        } else {
            guard.secrets.insert(name.to_string(), trimmed.to_string());
        }
        self.persist_locked(&guard)
    }

    pub fn get_secret(&self, name: &str) -> Option<String> {
        let guard = match self.data.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.secrets.get(name).cloned()
    }

    pub fn has_secret(&self, name: &str) -> bool {
        let guard = match self.data.read() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.secrets.contains_key(name)
    }

    pub fn delete_secret(&self, name: &str) -> Result<(), AuthError> {
        let mut guard = match self.data.write() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.secrets.remove(name);
        self.persist_locked(&guard)
    }

    /// Validate a bearer/query token against panic lock, revocation, expiry, and route scope.
    pub fn validate_token(
        &self,
        token: &str,
        required_scope: Option<&str>,
    ) -> Option<ValidatedKey> {
        if self.is_panic() {
            return None;
        }
        let trimmed = token.trim();
        if !trimmed.starts_with(KEY_PREFIX) || trimmed.len() != KEY_PREFIX.len() + KEY_RANDOM_LEN {
            return None;
        }

        let now = Utc::now();
        let digest = sha256_hex(trimmed.as_bytes());

        // Fast path: check in-memory SHA-256 cache first, still re-checking live status and scope.
        if let Ok(cache) = self.token_cache.read() {
            if let Some(cached_id) = cache.get(&digest) {
                let guard = match self.data.read() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                if let Some(rec) = guard.keys.iter().find(|k| k.id == *cached_id) {
                    if rec.is_active(now) && scope_allows(&rec.scope, required_scope) {
                        return Some(ValidatedKey {
                            id: rec.id.clone(),
                            label: rec.label.clone(),
                            scope: rec.scope.clone(),
                        });
                    }
                    return None;
                }
            }
        }

        // Slow path: Argon2id verification against active candidate records matching prefix.
        let candidates: Vec<(String, String, String, String)> = {
            let guard = match self.data.read() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard
                .keys
                .iter()
                .filter(|k| k.is_active(now))
                .filter(|k| {
                    trimmed.len() >= k.key_prefix.len()
                        && trimmed.as_bytes()[..k.key_prefix.len()]
                            .ct_eq(k.key_prefix.as_bytes())
                            .unwrap_u8()
                            == 1
                })
                .map(|k| {
                    (
                        k.id.clone(),
                        k.label.clone(),
                        k.scope.clone(),
                        k.key_hash.clone(),
                    )
                })
                .collect()
        };

        for (id, label, scope, key_hash) in candidates {
            if verify_api_key(trimmed, &key_hash) {
                if let Ok(mut cache) = self.token_cache.write() {
                    cache.insert(digest, id.clone());
                }
                if scope_allows(&scope, required_scope) {
                    return Some(ValidatedKey { id, label, scope });
                }
                return None;
            }
        }

        None
    }

    fn persist_locked(&self, data: &VaultData) -> Result<(), AuthError> {
        let json = serde_json::to_vec(data)?;
        let encrypted = encrypt_bytes(&self.master_key, &json)?;
        write_secret_atomic(&self.vault_path, &encrypted)?;
        Ok(())
    }
}

pub fn generate_api_key() -> String {
    let mut out = String::with_capacity(KEY_PREFIX.len() + KEY_RANDOM_LEN);
    out.push_str(KEY_PREFIX);

    let mut buf = [0u8; 64];
    let mut generated = 0usize;
    // Rejection sampling (< 248 = 62 * 4) ensures unbiased base62 characters.
    while generated < KEY_RANDOM_LEN {
        OsRng.fill_bytes(&mut buf);
        for b in buf {
            if b < 248 {
                let idx = (b % 62) as usize;
                out.push(BASE62[idx] as char);
                generated += 1;
                if generated == KEY_RANDOM_LEN {
                    break;
                }
            }
        }
    }
    out
}

pub fn hash_api_key(plaintext: &str) -> Result<String, AuthError> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(plaintext.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| AuthError::Crypto(e.to_string()))
}

pub fn verify_api_key(plaintext: &str, stored_hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(stored_hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(plaintext.as_bytes(), &parsed)
        .is_ok()
}

pub fn normalize_scope(scope: &str) -> Result<String, AuthError> {
    let s = scope.trim();
    if s.is_empty() || s == "*" {
        return Ok("*".to_string());
    }
    if let Some(slug) = s.strip_prefix("d/") {
        if wire_core::is_valid_slug(slug) {
            return Ok(format!("d/{slug}"));
        }
    }
    Err(AuthError::InvalidScope(s.to_string()))
}

/// Global (`*`) keys access everything; `d/<slug>` keys ONLY access `/mcp/d/<slug>`.
pub fn scope_allows(key_scope: &str, required_scope: Option<&str>) -> bool {
    if key_scope == "*" {
        return true;
    }
    match required_scope {
        Some(req) => key_scope == req,
        None => false,
    }
}

pub fn parse_ttl(raw: &str, now: DateTime<Utc>) -> Result<Option<DateTime<Utc>>, AuthError> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() || s == "never" || s == "none" || s == "0" {
        return Ok(None);
    }

    let split_idx = s
        .find(|c: char| !c.is_ascii_digit())
        .ok_or_else(|| AuthError::InvalidTtl(raw.to_string()))?;
    let (num_str, unit) = s.split_at(split_idx);
    let value: i64 = num_str
        .parse()
        .map_err(|_| AuthError::InvalidTtl(raw.to_string()))?;
    if value <= 0 {
        return Err(AuthError::InvalidTtl(raw.to_string()));
    }

    let dur = match unit {
        "s" => Duration::seconds(value),
        "m" => Duration::minutes(value),
        "h" => Duration::hours(value),
        "d" => Duration::days(value),
        "w" => Duration::days(value.saturating_mul(7)),
        _ => return Err(AuthError::InvalidTtl(raw.to_string())),
    };

    Ok(Some(now + dur))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn key_format_and_argon2_verification() {
        let key = generate_api_key();
        assert!(key.starts_with("wire_"));
        assert_eq!(key.len(), KEY_PREFIX.len() + KEY_RANDOM_LEN);
        assert!(key[KEY_PREFIX.len()..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric()));

        let hash = hash_api_key(&key).unwrap();
        assert!(verify_api_key(&key, &hash));
        assert!(!verify_api_key(
            "wire_00000000000000000000000000000000",
            &hash
        ));
    }

    #[test]
    fn ttl_parsing_and_expiration() {
        let now = Utc::now();
        assert_eq!(parse_ttl("never", now).unwrap(), None);
        assert!(parse_ttl("10m", now).unwrap().unwrap() > now);
        assert!(parse_ttl("24h", now).unwrap().unwrap() > now + Duration::hours(23));
        assert!(parse_ttl("30d", now).unwrap().unwrap() > now + Duration::days(29));
        assert!(parse_ttl("-5m", now).is_err());
        assert!(parse_ttl("12x", now).is_err());

        let rec = ApiKeyRecord {
            id: "1".to_string(),
            label: "expired".to_string(),
            key_prefix: "wire_aaaaaa".to_string(),
            key_hash: "unused".to_string(),
            scope: "*".to_string(),
            created_at: now - Duration::hours(2),
            expires_at: Some(now - Duration::minutes(1)),
            revoked: false,
        };
        assert!(rec.is_expired(now));
        assert!(!rec.is_active(now));
    }

    #[test]
    fn scope_enforcement_and_vault_persistence() {
        assert!(scope_allows("*", None));
        assert!(scope_allows("*", Some("d/repo-a")));
        assert!(scope_allows("d/repo-a", Some("d/repo-a")));
        assert!(!scope_allows("d/repo-a", Some("d/repo-b")));
        assert!(!scope_allows("d/repo-a", None));

        let dir = tempdir().unwrap();
        let key_path = dir.path().join("master.key");
        let vault_path = dir.path().join("vault.enc");

        let store = AuthStore::open(&key_path, &vault_path).unwrap();
        let created = store.create_key("ci", "d/alpha", "24h").unwrap();

        // Reload from encrypted vault on disk and verify persistence + scope.
        let reloaded = AuthStore::open(&key_path, &vault_path).unwrap();
        assert!(reloaded
            .validate_token(&created.key, Some("d/alpha"))
            .is_some());
        assert!(reloaded
            .validate_token(&created.key, Some("d/beta"))
            .is_none());
        assert!(reloaded.validate_token(&created.key, None).is_none());

        // Panic lock rejects even valid keys immediately.
        reloaded.set_panic(true);
        assert!(reloaded
            .validate_token(&created.key, Some("d/alpha"))
            .is_none());
        reloaded.set_panic(false);
        assert!(reloaded
            .validate_token(&created.key, Some("d/alpha"))
            .is_some());

        // Revocation invalidates the in-memory cache immediately.
        reloaded.revoke_key(&created.record.id).unwrap();
        assert!(reloaded
            .validate_token(&created.key, Some("d/alpha"))
            .is_none());
    }
}
