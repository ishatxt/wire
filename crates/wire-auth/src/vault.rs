use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use rand::rngs::OsRng;
use rand::RngCore;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;

const VAULT_MAGIC: &[u8; 4] = b"WVA1";
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;

static VAULT_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Error)]
pub enum VaultError {
    #[error("invalid master key length at {0} (expected 32 bytes)")]
    InvalidKeyLength(String),
    #[error("corrupted vault file format")]
    InvalidFormat,
    #[error("vault encryption/decryption failed: {0}")]
    Crypto(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

/// Load the 256-bit master key from `key_path`, or generate a new one with `0600` permissions.
pub fn load_or_create_master_key(key_path: &Path) -> Result<[u8; KEY_LEN], VaultError> {
    if key_path.exists() {
        let bytes = fs::read(key_path)?;
        if bytes.len() != KEY_LEN {
            return Err(VaultError::InvalidKeyLength(key_path.display().to_string()));
        }
        let mut key = [0u8; KEY_LEN];
        key.copy_from_slice(&bytes);
        return Ok(key);
    }

    if let Some(parent) = key_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let mut key = [0u8; KEY_LEN];
    OsRng.fill_bytes(&mut key);
    write_secret_atomic(key_path, &key)?;
    Ok(key)
}

pub fn encrypt_bytes(key: &[u8; KEY_LEN], plaintext: &[u8]) -> Result<Vec<u8>, VaultError> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| VaultError::Crypto(e.to_string()))?;
    let mut nonce_bytes = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);

    let ciphertext = cipher
        .encrypt(nonce, plaintext)
        .map_err(|e| VaultError::Crypto(e.to_string()))?;

    let mut out = Vec::with_capacity(VAULT_MAGIC.len() + NONCE_LEN + ciphertext.len());
    out.extend_from_slice(VAULT_MAGIC);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

pub fn decrypt_bytes(key: &[u8; KEY_LEN], blob: &[u8]) -> Result<Vec<u8>, VaultError> {
    let header_len = VAULT_MAGIC.len() + NONCE_LEN;
    if blob.len() < header_len || &blob[..VAULT_MAGIC.len()] != VAULT_MAGIC {
        return Err(VaultError::InvalidFormat);
    }

    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| VaultError::Crypto(e.to_string()))?;
    let nonce = Nonce::from_slice(&blob[VAULT_MAGIC.len()..header_len]);
    let ciphertext = &blob[header_len..];

    cipher
        .decrypt(nonce, ciphertext)
        .map_err(|e| VaultError::Crypto(e.to_string()))
}

pub fn write_secret_atomic(target: &Path, bytes: &[u8]) -> Result<(), VaultError> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let seq = VAULT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".wire-vault-{}-{seq}.tmp", std::process::id()));

    let write_res = (|| -> Result<(), std::io::Error> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file: File = opts.open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(VaultError::Io(err));
    }

    if let Err(err) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(VaultError::Io(err));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(target, fs::Permissions::from_mode(0o600));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn aes_gcm_vault_round_trip_and_tamper_detection() {
        let dir = tempdir().unwrap();
        let key_path = dir.path().join("master.key");
        let key = load_or_create_master_key(&key_path).unwrap();
        let loaded_key = load_or_create_master_key(&key_path).unwrap();
        assert_eq!(key, loaded_key);

        let plaintext = br#"{"keys":[{"id":"1","label":"demo"}]}"#;
        let mut encrypted = encrypt_bytes(&key, plaintext).unwrap();
        assert_ne!(&encrypted[..], &plaintext[..]);

        let decrypted = decrypt_bytes(&key, &encrypted).unwrap();
        assert_eq!(decrypted, plaintext);

        // Flip a byte in ciphertext and ensure GCM rejects tampering.
        let last = encrypted.len() - 1;
        encrypted[last] ^= 0xAA;
        assert!(decrypt_bytes(&key, &encrypted).is_err());

        // Wrong key must fail decryption.
        let other_key = [7u8; KEY_LEN];
        let valid_blob = encrypt_bytes(&key, plaintext).unwrap();
        assert!(decrypt_bytes(&other_key, &valid_blob).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn master_key_uses_0600_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir().unwrap();
        let key_path = dir.path().join("master.key");
        load_or_create_master_key(&key_path).unwrap();
        let mode = fs::metadata(&key_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}
