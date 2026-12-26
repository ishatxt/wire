//! Pure-Rust QUIC listener (0-RTT capable with pinned self-signed cert) and HTTPS fallback.

use anyhow::{Context, Result};
use rcgen::generate_simple_self_signed;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};

/// ALPN protocol identifier negotiated between `wire` mesh peers.
pub const QUIC_ALPN: &[u8] = b"wire-mesh/2";

/// Self-signed TLS identity persisted under `~/.wire/mesh/` with SHA-256 fingerprint pinning.
#[derive(Debug, Clone)]
pub struct NodeIdentity {
    pub cert_der: Vec<u8>,
    pub key_der: Vec<u8>,
    pub fingerprint_sha256: String,
}

/// Handle to a running background QUIC endpoint.
pub struct QuicHandle {
    pub local_addr: SocketAddr,
    pub fingerprint_sha256: String,
    task: JoinHandle<()>,
}

impl QuicHandle {
    /// Gracefully abort the background accept loop.
    pub fn abort(&self) {
        self.task.abort();
    }
}

/// Wire frame exchanged over a bidirectional QUIC mesh stream.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MeshFrame {
    Ping {
        node: String,
    },
    Pong {
        node: String,
        version: String,
        os: String,
    },
}

/// Load or generate a self-signed Ed25519/ECDSA node certificate inside `config_dir/mesh/`.
pub fn ensure_node_identity(config_dir: &Path) -> Result<NodeIdentity> {
    let mesh_dir = config_dir.join("mesh");
    std::fs::create_dir_all(&mesh_dir)
        .with_context(|| format!("failed to create mesh dir {}", mesh_dir.display()))?;

    let cert_path = mesh_dir.join("node.cert.der");
    let key_path = mesh_dir.join("node.key.der");

    let (cert_der, key_der) = if cert_path.exists() && key_path.exists() {
        let cert = std::fs::read(&cert_path).context("read mesh cert")?;
        let key = std::fs::read(&key_path).context("read mesh key")?;
        (cert, key)
    } else {
        let generated =
            generate_simple_self_signed(vec!["wire.local".to_string(), "localhost".to_string()])
                .context("generate self-signed mesh cert")?;
        let cert = generated.cert.der().to_vec();
        let key = generated.key_pair.serialize_der();

        std::fs::write(&cert_path, &cert).context("write mesh cert")?;
        std::fs::write(&key_path, &key).context("write mesh key")?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o600));
        }

        (cert, key)
    };

    let fingerprint_sha256 = sha256_hex(&cert_der);
    Ok(NodeIdentity {
        cert_der,
        key_der,
        fingerprint_sha256,
    })
}

/// Start the pure-Rust QUIC mesh listener on `bind_addr` (e.g., `0.0.0.0:55556`).
pub fn start_quic_listener(
    bind_addr: SocketAddr,
    identity: &NodeIdentity,
    local_node_name: String,
) -> Result<QuicHandle> {
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let _ = provider.clone().install_default();

    let cert = CertificateDer::from(identity.cert_der.clone());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(identity.key_der.clone()));

    let mut tls_cfg = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .context("configure rustls protocol versions for QUIC")?
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .context("build rustls server config for QUIC")?;
    tls_cfg.alpn_protocols = vec![QUIC_ALPN.to_vec()];
    tls_cfg.max_early_data_size = u32::MAX;

    let quic_crypto = quinn::crypto::rustls::QuicServerConfig::try_from(tls_cfg)
        .context("wrap rustls config into quinn QuicServerConfig")?;
    let server_cfg = quinn::ServerConfig::with_crypto(Arc::new(quic_crypto));

    let endpoint = quinn::Endpoint::server(server_cfg, bind_addr)
        .with_context(|| format!("bind QUIC UDP socket on {bind_addr}"))?;
    let local_addr = endpoint.local_addr().unwrap_or(bind_addr);
    let fingerprint = identity.fingerprint_sha256.clone();

    info!(addr = %local_addr, fp = %&fingerprint[..16.min(fingerprint.len())], "QUIC mesh listener started");

    let task = tokio::spawn(async move {
        while let Some(incoming) = endpoint.accept().await {
            let node_name = local_node_name.clone();
            tokio::spawn(async move {
                match incoming.await {
                    Ok(conn) => {
                        debug!(peer = %conn.remote_address(), "QUIC peer connected");
                        while let Ok((mut send, mut recv)) = conn.accept_bi().await {
                            let buf = match recv.read_to_end(64 * 1024).await {
                                Ok(b) => b,
                                Err(_) => break,
                            };
                            let reply = match serde_json::from_slice::<MeshFrame>(&buf) {
                                Ok(MeshFrame::Ping { .. }) => MeshFrame::Pong {
                                    node: node_name.clone(),
                                    version: env!("CARGO_PKG_VERSION").to_string(),
                                    os: std::env::consts::OS.to_string(),
                                },
                                _ => continue,
                            };
                            if let Ok(bytes) = serde_json::to_vec(&reply) {
                                let _ = send.write_all(&bytes).await;
                                let _ = send.finish();
                            }
                        }
                    }
                    Err(err) => {
                        warn!(error = %err, "QUIC handshake failed");
                    }
                }
            });
        }
    });

    Ok(QuicHandle {
        local_addr,
        fingerprint_sha256: fingerprint,
        task,
    })
}

/// Forward an MCP JSON-RPC payload to a remote peer over the HTTPS fallback transport.
pub async fn forward_https_mcp(
    peer_addr: &str,
    bearer_token: Option<&str>,
    payload: &serde_json::Value,
) -> Result<serde_json::Value> {
    let base = peer_addr.trim_end_matches('/');
    let url = if base.starts_with("http://") || base.starts_with("https://") {
        if base.ends_with("/mcp") {
            base.to_string()
        } else {
            format!("{base}/mcp")
        }
    } else {
        format!("http://{base}/mcp")
    };

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .context("build HTTPS fallback client")?;

    let mut req = client.post(&url).json(payload);
    if let Some(tok) = bearer_token {
        req = req.bearer_auth(tok);
    }

    let resp = req
        .send()
        .await
        .with_context(|| format!("forward MCP request to {url}"))?;
    let body = resp
        .json::<serde_json::Value>()
        .await
        .context("decode remote MCP JSON-RPC response")?;
    Ok(body)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_and_persists_pinned_node_identity() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let id1 = ensure_node_identity(tmp.path()).expect("generate identity");
        assert_eq!(id1.fingerprint_sha256.len(), 64);
        assert!(!id1.cert_der.is_empty());
        assert!(!id1.key_der.is_empty());

        let id2 = ensure_node_identity(tmp.path()).expect("reload identity");
        assert_eq!(id1.fingerprint_sha256, id2.fingerprint_sha256);
    }
}
