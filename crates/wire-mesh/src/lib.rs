//! P2P QUIC transport and multi-device fleet mesh for `wire` v2.0.
//!
//! Devices connect over UDP QUIC (0-RTT capable with self-signed pinned TLS
//! certificates generated via `rcgen`) and fall back cleanly to HTTPS when UDP
//! is blocked by restrictive firewalls.

pub mod fleet;
pub mod quic;

pub use fleet::{
    generate_join_token, parse_target_arg, FleetNode, FleetRegistry, FleetSnapshot, FleetTransport,
    JoinTokenInfo, DEFAULT_HEARTBEAT_TIMEOUT_SECS,
};
pub use quic::{
    ensure_node_identity, forward_https_mcp, start_quic_listener, NodeIdentity, QuicHandle,
    QUIC_ALPN,
};
