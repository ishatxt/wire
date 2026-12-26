//! Fleet node registry, join tokens, heartbeat tracking, and `@node` target routing.

use chrono::{DateTime, Duration, Utc};
use rand::{distributions::Alphanumeric, Rng};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use subtle::ConstantTimeEq;
use tokio::sync::RwLock;
use uuid::Uuid;

/// Nodes without a heartbeat inside this window transition to offline.
pub const DEFAULT_HEARTBEAT_TIMEOUT_SECS: i64 = 45;

/// Transport used to reach a fleet peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FleetTransport {
    Local,
    Quic,
    Https,
}

/// Live metadata tracked per connected device in the mesh.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FleetNode {
    pub id: String,
    pub name: String,
    pub addr: String,
    pub transport: FleetTransport,
    pub cert_fingerprint: Option<String>,
    pub os: String,
    pub version: String,
    pub online: bool,
    pub ping_ms: f64,
    pub cpu_percent: f32,
    pub ram_percent: f32,
    pub last_seen: DateTime<Utc>,
    pub joined_at: DateTime<Utc>,
}

/// One-time short-lived join token issued by the hub node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinTokenInfo {
    pub token: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub used: bool,
}

/// Serialized snapshot returned by `GET /api/fleet`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FleetSnapshot {
    pub local_node: String,
    pub online_count: usize,
    pub total_count: usize,
    pub nodes: Vec<FleetNode>,
}

/// Generate a high-entropy join token formatted as `wjoin_<32 chars>`.
pub fn generate_join_token() -> String {
    let body: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(32)
        .map(char::from)
        .collect();
    format!("wjoin_{body}")
}

/// Parse an optional `@node` prefix or target parameter (e.g., `"@vps"` -> `"vps"`).
/// Returns `None` when empty or pointing at the local node (`"local"`).
pub fn parse_target_arg(target: Option<&str>) -> Option<String> {
    let raw = target?.trim();
    if raw.is_empty() {
        return None;
    }
    let normalized = raw
        .strip_prefix('@')
        .unwrap_or(raw)
        .trim()
        .to_ascii_lowercase();
    if normalized.is_empty() || normalized == "local" || normalized == "self" {
        return None;
    }
    Some(normalized)
}

/// Thread-safe in-memory fleet mesh registry.
#[derive(Clone)]
pub struct FleetRegistry {
    local_name: String,
    inner: Arc<RwLock<FleetInner>>,
    heartbeat_timeout: Duration,
}

struct FleetInner {
    nodes: HashMap<String, FleetNode>,
    tokens: HashMap<String, JoinTokenInfo>,
}

impl FleetRegistry {
    /// Create a registry pre-seeded with the local hub node.
    pub fn new(local_name: impl Into<String>, local_addr: impl Into<String>) -> Self {
        let name = local_name.into();
        let now = Utc::now();
        let mut nodes = HashMap::new();
        nodes.insert(
            "local".to_string(),
            FleetNode {
                id: "local".to_string(),
                name: name.clone(),
                addr: local_addr.into(),
                transport: FleetTransport::Local,
                cert_fingerprint: None,
                os: std::env::consts::OS.to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                online: true,
                ping_ms: 0.1,
                cpu_percent: 0.0,
                ram_percent: 0.0,
                last_seen: now,
                joined_at: now,
            },
        );

        Self {
            local_name: name,
            inner: Arc::new(RwLock::new(FleetInner {
                nodes,
                tokens: HashMap::new(),
            })),
            heartbeat_timeout: Duration::seconds(DEFAULT_HEARTBEAT_TIMEOUT_SECS),
        }
    }

    /// Issue a new join token valid for `ttl_secs`.
    pub async fn issue_token(&self, ttl_secs: i64) -> JoinTokenInfo {
        let now = Utc::now();
        let info = JoinTokenInfo {
            token: generate_join_token(),
            created_at: now,
            expires_at: now + Duration::seconds(ttl_secs.max(60)),
            used: false,
        };
        let mut inner = self.inner.write().await;
        inner.tokens.retain(|_, t| !t.used && t.expires_at > now);
        inner.tokens.insert(info.token.clone(), info.clone());
        info
    }

    /// Constant-time verify and consume a join token.
    pub async fn consume_token(&self, candidate: &str) -> bool {
        let now = Utc::now();
        let mut inner = self.inner.write().await;
        let matched = inner.tokens.iter().find_map(|(k, v)| {
            if !v.used && v.expires_at > now && bool::from(k.as_bytes().ct_eq(candidate.as_bytes()))
            {
                Some(k.clone())
            } else {
                None
            }
        });
        if let Some(key) = matched {
            if let Some(tok) = inner.tokens.get_mut(&key) {
                tok.used = true;
            }
            return true;
        }
        false
    }

    /// Register or refresh a remote peer node.
    pub async fn upsert_node(
        &self,
        name: String,
        addr: String,
        transport: FleetTransport,
        cert_fingerprint: Option<String>,
        os: String,
        version: String,
    ) -> FleetNode {
        let now = Utc::now();
        let normalized_name = name.trim().to_ascii_lowercase();
        let mut inner = self.inner.write().await;
        if let Some(existing) = inner
            .nodes
            .values_mut()
            .find(|n| n.name.eq_ignore_ascii_case(&normalized_name) && n.id != "local")
        {
            existing.addr = addr;
            existing.transport = transport;
            existing.cert_fingerprint = cert_fingerprint;
            existing.os = os;
            existing.version = version;
            existing.online = true;
            existing.last_seen = now;
            return existing.clone();
        }

        let id = format!("node_{}", &Uuid::new_v4().simple().to_string()[..8]);
        let node = FleetNode {
            id: id.clone(),
            name: normalized_name,
            addr,
            transport,
            cert_fingerprint,
            os,
            version,
            online: true,
            ping_ms: 0.0,
            cpu_percent: 0.0,
            ram_percent: 0.0,
            last_seen: now,
            joined_at: now,
        };
        inner.nodes.insert(id, node.clone());
        node
    }

    /// Update heartbeat telemetry for the local node.
    pub async fn update_local_stats(&self, cpu_percent: f32, ram_percent: f32) {
        let mut inner = self.inner.write().await;
        if let Some(local) = inner.nodes.get_mut("local") {
            local.cpu_percent = cpu_percent;
            local.ram_percent = ram_percent;
            local.last_seen = Utc::now();
            local.online = true;
        }
    }

    /// Record a peer heartbeat.
    pub async fn heartbeat(
        &self,
        node_ref: &str,
        ping_ms: f64,
        cpu_percent: f32,
        ram_percent: f32,
    ) -> bool {
        let mut inner = self.inner.write().await;
        let now = Utc::now();
        if let Some(node) = inner
            .nodes
            .values_mut()
            .find(|n| n.id == node_ref || n.name.eq_ignore_ascii_case(node_ref))
        {
            node.ping_ms = ping_ms;
            node.cpu_percent = cpu_percent;
            node.ram_percent = ram_percent;
            node.last_seen = now;
            node.online = true;
            return true;
        }
        false
    }

    /// Look up a peer by ID or `@name`.
    pub async fn resolve_node(&self, target: &str) -> Option<FleetNode> {
        let normalized = target.strip_prefix('@').unwrap_or(target).trim();
        let inner = self.inner.read().await;
        let now = Utc::now();
        inner
            .nodes
            .values()
            .find(|n| n.id == normalized || n.name.eq_ignore_ascii_case(normalized))
            .cloned()
            .map(|mut n| {
                if n.id != "local" && (now - n.last_seen) > self.heartbeat_timeout {
                    n.online = false;
                }
                n
            })
    }

    /// Remove a remote node from the registry. Never removes `"local"`.
    pub async fn remove_node(&self, node_id: &str) -> bool {
        if node_id == "local" {
            return false;
        }
        let mut inner = self.inner.write().await;
        inner.nodes.remove(node_id).is_some()
    }

    /// Mark stale peers offline and return a sorted snapshot.
    pub async fn snapshot(&self) -> FleetSnapshot {
        let now = Utc::now();
        let mut inner = self.inner.write().await;
        for node in inner.nodes.values_mut() {
            if node.id != "local" && (now - node.last_seen) > self.heartbeat_timeout {
                node.online = false;
            }
        }
        let mut nodes: Vec<FleetNode> = inner.nodes.values().cloned().collect();
        nodes.sort_by(|a, b| {
            let a_local = a.id == "local";
            let b_local = b.id == "local";
            b_local.cmp(&a_local).then_with(|| a.name.cmp(&b.name))
        });
        let total_count = nodes.len();
        let online_count = nodes.iter().filter(|n| n.online).count();
        FleetSnapshot {
            local_node: self.local_name.clone(),
            online_count,
            total_count,
            nodes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_target_arg_strips_at_prefix_and_ignores_local() {
        assert_eq!(parse_target_arg(Some("@vps")), Some("vps".to_string()));
        assert_eq!(
            parse_target_arg(Some("Desktop")),
            Some("desktop".to_string())
        );
        assert_eq!(parse_target_arg(Some("@local")), None);
        assert_eq!(parse_target_arg(Some("")), None);
        assert_eq!(parse_target_arg(None), None);
    }

    #[tokio::test]
    async fn fleet_registry_manages_tokens_and_nodes() {
        let reg = FleetRegistry::new("local", "127.0.0.1:55555");
        let tok = reg.issue_token(300).await;
        assert!(tok.token.starts_with("wjoin_"));
        assert!(reg.consume_token(&tok.token).await);
        assert!(
            !reg.consume_token(&tok.token).await,
            "token must be single-use"
        );

        let node = reg
            .upsert_node(
                "vps".to_string(),
                "10.0.0.5:55556".to_string(),
                FleetTransport::Quic,
                Some("deadbeef".to_string()),
                "linux".to_string(),
                "2.0.0".to_string(),
            )
            .await;
        assert!(reg.heartbeat(&node.id, 14.2, 22.5, 48.0).await);

        let snap = reg.snapshot().await;
        assert_eq!(snap.total_count, 2);
        assert_eq!(snap.online_count, 2);
        assert_eq!(snap.nodes[0].id, "local");
        assert_eq!(snap.nodes[1].name, "vps");
        assert_eq!(snap.nodes[1].transport, FleetTransport::Quic);

        assert!(!reg.remove_node("local").await);
        assert!(reg.remove_node(&node.id).await);
        assert_eq!(reg.snapshot().await.total_count, 1);
    }
}
