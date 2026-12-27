//! Non-blocking in-app GitHub Release update checker and SHA-256-verified atomic updater
//! for `https://github.com/ishatxt/wire`.

use anyhow::{bail, Context, Result};
#[cfg(target_os = "linux")]
use flate2::read::GzDecoder;
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::fs;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::io::{Cursor, Read};
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::process::Command;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
#[cfg(target_os = "linux")]
use tar::Archive;
use tokio::sync::RwLock;

const LATEST_RELEASE_API: &str = "https://api.github.com/repos/ishatxt/wire/releases/latest";
const RELEASE_FALLBACK_URL: &str = "https://github.com/ishatxt/wire/releases/latest";
const CACHE_TTL: Duration = Duration::from_secs(6 * 60 * 60);
const CHECK_TIMEOUT: Duration = Duration::from_secs(5);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_ASSET_BYTES: usize = 128 * 1024 * 1024;
const ALLOWED_DOWNLOAD_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

#[derive(Debug, Clone, Serialize)]
pub struct UpdateStatus {
    pub current: String,
    pub latest: String,
    pub update_available: bool,
    pub release_url: String,
    pub notes: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<String>,
}

impl UpdateStatus {
    fn current_only() -> Self {
        let cur = env!("CARGO_PKG_VERSION").to_string();
        Self {
            current: cur.clone(),
            latest: cur,
            update_available: false,
            release_url: RELEASE_FALLBACK_URL.to_string(),
            notes: String::new(),
            asset_name: None,
            checked_at: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ApplyResult {
    pub ok: bool,
    pub version: String,
    pub asset_name: String,
    pub sha256: String,
    pub action: String,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

struct CachedRelease {
    checked: Instant,
    status: UpdateStatus,
    assets: Vec<GhAsset>,
}

pub struct Updater {
    client: reqwest::Client,
    dl_client: reqwest::Client,
    cache: RwLock<Option<CachedRelease>>,
}

impl Default for Updater {
    fn default() -> Self {
        Self::new()
    }
}

impl Updater {
    pub fn new() -> Self {
        let ua = concat!("wire-daemon/", env!("CARGO_PKG_VERSION"));
        let client = reqwest::Client::builder()
            .timeout(CHECK_TIMEOUT)
            .user_agent(ua)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let dl_client = reqwest::Client::builder()
            .timeout(DOWNLOAD_TIMEOUT)
            .user_agent(ua)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            client,
            dl_client,
            cache: RwLock::new(None),
        }
    }

    /// Return cached update status (re-checking GitHub at most every 6 hours unless `force` is set).
    /// Fails silently offline so startup and dashboard calls never block or error.
    pub async fn check(&self, force: bool) -> UpdateStatus {
        if !force {
            if let Some(cached) = self.cache.read().await.as_ref() {
                if cached.checked.elapsed() < CACHE_TTL {
                    return cached.status.clone();
                }
            }
        }

        match self.fetch_latest().await {
            Ok((status, assets)) => {
                *self.cache.write().await = Some(CachedRelease {
                    checked: Instant::now(),
                    status: status.clone(),
                    assets,
                });
                status
            }
            Err(err) => {
                tracing::debug!("update check skipped (offline or unavailable): {err}");
                self.cache
                    .read()
                    .await
                    .as_ref()
                    .map(|c| c.status.clone())
                    .unwrap_or_else(UpdateStatus::current_only)
            }
        }
    }

    /// Download the matching release artifact and `checksums.txt`, strictly verify SHA-256,
    /// atomically replace the running binary (or launch the verified Windows installer), and
    /// return metadata so the caller can initiate a clean exit/restart.
    pub async fn download_and_apply(&self) -> Result<ApplyResult> {
        let (status, assets) = self.fetch_latest().await?;
        if !status.update_available {
            bail!(
                "already running the latest version (v{})",
                status.current
            );
        }

        let target_asset_name = select_asset_name(&assets)
            .context("no matching release binary found for this platform")?;
        let asset = assets
            .iter()
            .find(|a| a.name == target_asset_name)
            .context("release asset disappeared")?;
        let checksum_asset = assets
            .iter()
            .find(|a| a.name == "checksums.txt")
            .context("release is missing checksums.txt; aborting update for safety")?;

        validate_github_download_url(&checksum_asset.browser_download_url)?;
        validate_github_download_url(&asset.browser_download_url)?;

        let checksum_text = self
            .fetch_bytes_capped(&checksum_asset.browser_download_url, 256 * 1024)
            .await?;
        let checksum_str =
            String::from_utf8(checksum_text).context("checksums.txt is not valid UTF-8")?;
        let expected_sha = parse_checksum_for_asset(&checksum_str, &asset.name)
            .with_context(|| format!("checksum missing for {} in checksums.txt", asset.name))?;

        let payload = self
            .fetch_bytes_capped(&asset.browser_download_url, MAX_ASSET_BYTES)
            .await?;
        let actual_sha = sha256_hex_bytes(&payload);
        if !constant_time_hex_eq(&actual_sha, &expected_sha) {
            bail!(
                "SHA-256 verification failed for {} (expected {}, got {})",
                asset.name,
                expected_sha,
                actual_sha
            );
        }

        let asset_name = asset.name.clone();
        let version = status.latest.clone();
        let action = tokio::task::spawn_blocking(move || apply_verified_asset(&asset_name, &payload))
            .await
            .context("updater task panicked")??;

        Ok(ApplyResult {
            ok: true,
            version,
            asset_name: asset.name.clone(),
            sha256: actual_sha,
            action,
        })
    }

    async fn fetch_latest(&self) -> Result<(UpdateStatus, Vec<GhAsset>)> {
        let resp = self
            .client
            .get(LATEST_RELEASE_API)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .context("GitHub release request failed")?;
        if !resp.status().is_success() {
            bail!("GitHub API returned HTTP {}", resp.status());
        }
        let release: GhRelease = resp
            .json()
            .await
            .context("invalid GitHub release JSON")?;

        let current_raw = env!("CARGO_PKG_VERSION");
        let latest_raw = release.tag_name.trim_start_matches('v').trim();
        let update_available = is_newer_semver(current_raw, latest_raw);
        let asset_name = select_asset_name(&release.assets).map(str::to_string);
        let notes: String = release.body.trim().chars().take(4000).collect();

        let status = UpdateStatus {
            current: current_raw.to_string(),
            latest: latest_raw.to_string(),
            update_available,
            release_url: if release.html_url.starts_with("https://github.com/ishatxt/wire/") {
                release.html_url
            } else {
                RELEASE_FALLBACK_URL.to_string()
            },
            notes,
            asset_name,
            checked_at: Some(chrono::Utc::now().to_rfc3339()),
        };

        Ok((status, release.assets))
    }

    async fn fetch_bytes_capped(&self, raw_url: &str, max_bytes: usize) -> Result<Vec<u8>> {
        validate_github_download_url(raw_url)?;
        let resp = self
            .dl_client
            .get(raw_url)
            .send()
            .await
            .with_context(|| format!("download failed: {raw_url}"))?;
        if !resp.status().is_success() {
            bail!("download returned HTTP {} for {raw_url}", resp.status());
        }
        // Validate final URL after redirects too.
        validate_github_download_url(resp.url().as_str())?;
        if let Some(len) = resp.content_length() {
            if len as usize > max_bytes {
                bail!("release asset exceeds safety size cap ({len} bytes)");
            }
        }
        let bytes = resp.bytes().await.context("read download stream failed")?;
        if bytes.len() > max_bytes {
            bail!("release asset exceeds safety size cap ({} bytes)", bytes.len());
        }
        Ok(bytes.to_vec())
    }
}

pub fn is_newer_semver(current: &str, candidate: &str) -> bool {
    let cur = Version::parse(current.trim_start_matches('v').trim());
    let cand = Version::parse(candidate.trim_start_matches('v').trim());
    match (cur, cand) {
        (Ok(c), Ok(n)) => n > c,
        _ => false,
    }
}

pub fn validate_github_download_url(raw_url: &str) -> Result<()> {
    let parsed = reqwest::Url::parse(raw_url).context("invalid download URL")?;
    if parsed.scheme() != "https" {
        bail!("refusing non-HTTPS update URL");
    }
    let Some(host) = parsed.host_str() else {
        bail!("update URL missing host");
    };
    let lower_host = host.to_ascii_lowercase();
    if !ALLOWED_DOWNLOAD_HOSTS.iter().any(|h| lower_host == *h) {
        bail!("refusing update download from untrusted host: {lower_host}");
    }
    if lower_host == "github.com" && !parsed.path().starts_with("/ishatxt/wire/") {
        bail!("refusing update download outside github.com/ishatxt/wire/");
    }
    Ok(())
}

pub fn parse_checksum_for_asset(checksums_txt: &str, asset_name: &str) -> Option<String> {
    for line in checksums_txt.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(raw_name) = parts.next() else {
            continue;
        };
        let clean_name = raw_name.trim_start_matches('*').trim_start_matches("./");
        let base_name = clean_name.rsplit(['/', '\\']).next().unwrap_or(clean_name);
        if base_name == asset_name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn sha256_hex_bytes(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn constant_time_hex_eq(a: &str, b: &str) -> bool {
    let a_low = a.to_ascii_lowercase();
    let b_low = b.to_ascii_lowercase();
    a_low.len() == b_low.len() && a_low.as_bytes().ct_eq(b_low.as_bytes()).unwrap_u8() == 1
}

fn select_asset_name(assets: &[GhAsset]) -> Option<&str> {
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("APPIMAGE").is_some() {
            if let Some(a) = assets.iter().find(|a| a.name == "wire-x86_64.AppImage") {
                return Some(a.name.as_str());
            }
        }
        if let Some(a) = assets.iter().find(|a| a.name == "wire-linux-amd64.tar.gz") {
            return Some(a.name.as_str());
        }
        assets
            .iter()
            .find(|a| a.name == "wire-x86_64.AppImage")
            .map(|a| a.name.as_str())
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(a) = assets
            .iter()
            .find(|a| a.name == "wire-windows-amd64-setup.exe")
        {
            return Some(a.name.as_str());
        }
        assets
            .iter()
            .find(|a| a.name == "wire-windows-amd64.zip")
            .map(|a| a.name.as_str())
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = assets;
        None
    }
}

fn apply_verified_asset(asset_name: &str, payload: &[u8]) -> Result<String> {
    #[cfg(target_os = "linux")]
    {
        if asset_name.ends_with(".AppImage") {
            let target = std::env::var_os("APPIMAGE")
                .map(PathBuf::from)
                .unwrap_or_else(|| std::env::current_exe().unwrap_or_else(|_| PathBuf::from("wire")));
            atomic_replace_and_spawn(&target, payload)?;
            return Ok("replaced_appimage_restarting".to_string());
        }
        if asset_name.ends_with(".tar.gz") {
            let binary = extract_binary_from_targz(payload, "wire")?;
            let target = std::env::current_exe().context("resolve current executable path")?;
            atomic_replace_and_spawn(&target, &binary)?;
            return Ok("replaced_binary_restarting".to_string());
        }
        bail!("unsupported Linux release asset: {asset_name}");
    }

    #[cfg(target_os = "windows")]
    {
        if asset_name.ends_with("-setup.exe") {
            let installer_path = std::env::temp_dir().join("wire-windows-amd64-setup.exe");
            fs::write(&installer_path, payload).context("write verified installer")?;
            Command::new(&installer_path)
                .spawn()
                .context("launch verified Windows setup installer")?;
            return Ok("launched_installer_exiting".to_string());
        }
        if asset_name.ends_with(".zip") {
            let binary = extract_binary_from_zip(payload, "wire.exe")?;
            let target = std::env::current_exe().context("resolve current executable path")?;
            atomic_replace_and_spawn(&target, &binary)?;
            return Ok("replaced_binary_restarting".to_string());
        }
        bail!("unsupported Windows release asset: {asset_name}");
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (asset_name, payload);
        bail!("auto-update is currently supported on Linux and Windows")
    }
}

#[cfg(target_os = "linux")]
fn extract_binary_from_targz(bytes: &[u8], expected_name: &str) -> Result<Vec<u8>> {
    let gz = GzDecoder::new(Cursor::new(bytes));
    let mut archive = Archive::new(gz);
    for entry in archive.entries().context("read tar.gz entries")? {
        let mut entry = entry.context("read tar entry")?;
        let path = entry.path().context("read tar entry path")?;
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        let has_parent = path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir));
        if !has_parent && file_name == expected_name {
            let mut out = Vec::new();
            entry
                .by_ref()
                .take(MAX_ASSET_BYTES as u64)
                .read_to_end(&mut out)
                .context("extract binary from tar.gz")?;
            if out.is_empty() {
                bail!("extracted binary is empty");
            }
            return Ok(out);
        }
    }
    bail!("binary '{expected_name}' not found inside tar.gz archive")
}

#[cfg(target_os = "windows")]
fn extract_binary_from_zip(bytes: &[u8], expected_name: &str) -> Result<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).context("open zip archive")?;
    for i in 0..archive.len() {
        let file = archive.by_index(i).context("read zip entry")?;
        let Some(name) = file.enclosed_name() else {
            continue;
        };
        if name.file_name().and_then(|n| n.to_str()) == Some(expected_name) {
            let mut out = Vec::new();
            file.take(MAX_ASSET_BYTES as u64)
                .read_to_end(&mut out)
                .context("extract binary from zip")?;
            if out.is_empty() {
                bail!("extracted binary is empty");
            }
            return Ok(out);
        }
    }
    bail!("binary '{expected_name}' not found inside zip archive")
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn atomic_replace_and_spawn(target: &Path, new_bytes: &[u8]) -> Result<()> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("wire");
    let new_path = parent.join(format!("{file_name}.new"));
    let old_path = parent.join(format!("{file_name}.old"));

    fs::write(&new_path, new_bytes)
        .with_context(|| format!("write staged update {}", new_path.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&new_path, fs::Permissions::from_mode(0o755))
            .context("set executable permissions on updated binary")?;
    }

    if old_path.exists() {
        let _ = fs::remove_file(&old_path);
    }
    fs::rename(target, &old_path)
        .with_context(|| format!("move current binary to {}", old_path.display()))?;
    if let Err(err) = fs::rename(&new_path, target) {
        // Attempt rollback immediately.
        let _ = fs::rename(&old_path, target);
        bail!("failed to move updated binary into place: {err}");
    }

    // Spawn updated executable so it takes over once this process exits cleanly.
    let _ = Command::new(target).spawn();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_v_prefix() {
        assert!(is_newer_semver("3.0.0", "v3.1.0"));
        assert!(is_newer_semver("v3.0.0", "3.0.1"));
        assert!(!is_newer_semver("3.1.0", "3.1.0"));
        assert!(!is_newer_semver("3.1.0", "3.0.9"));
    }

    #[test]
    fn parses_sha256_checksum_manifest() {
        let digest = "a".repeat(64);
        let manifest = format!(
            "{digest}  wire-linux-amd64.tar.gz\n{} *./wire-windows-amd64.zip\n",
            "b".repeat(64)
        );
        assert_eq!(
            parse_checksum_for_asset(&manifest, "wire-linux-amd64.tar.gz"),
            Some(digest)
        );
        assert_eq!(
            parse_checksum_for_asset(&manifest, "wire-windows-amd64.zip"),
            Some("b".repeat(64))
        );
        assert_eq!(parse_checksum_for_asset(&manifest, "missing.bin"), None);
    }

    #[test]
    fn validates_github_download_origins() {
        assert!(validate_github_download_url(
            "https://github.com/ishatxt/wire/releases/download/v3.1.0/checksums.txt"
        )
        .is_ok());
        assert!(validate_github_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset/123"
        )
        .is_ok());
        assert!(validate_github_download_url("http://github.com/ishatxt/wire/foo").is_err());
        assert!(validate_github_download_url("https://evil.example/wire.exe").is_err());
        assert!(validate_github_download_url("https://github.com/other/repo/wire").is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn extracts_binary_from_targz_safely() {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        {
            let mut tar = tar::Builder::new(&mut encoder);
            let data = b"#!/bin/sh\necho ok\n";
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            tar.append_data(&mut header, "wire", &data[..]).unwrap();
            tar.finish().unwrap();
        }
        let tgz = encoder.finish().unwrap();
        let out = extract_binary_from_targz(&tgz, "wire").unwrap();
        assert_eq!(out, b"#!/bin/sh\necho ok\n");
    }
}
