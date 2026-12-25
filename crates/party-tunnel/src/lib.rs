//! `party-tunnel` — opt-in remote exposure of the local guest server.
//!
//! The crate embeds the official [`opentunnel`] Rust client (0.7.0) and exposes a single
//! synchronous route primitive: start a TCP route from a public HTTPS/WSS URL to a loopback
//! port, and stop it again. [`TunnelManager`] adds the party-level invariants: at most one
//! active lease, idempotent teardown, best-effort cleanup on drop, bounded/redacted error
//! details, and a serializable [`TunnelStatus`] for the Host UI and Party Doctor.
//!
//! Remote access is off by default. The caller (Tauri IPC / `party-node`) is responsible for
//! obtaining explicit Host consent before calling [`TunnelManager::start`], and for never
//! logging invite URLs or tokens carried in URL fragments.

mod error;
mod fake;
mod manager;
mod provider;
mod types;

pub use error::{MAX_DETAIL_CHARS, TunnelError, sanitize_detail};
pub use fake::FakeTunnel;
pub use manager::TunnelManager;
pub use provider::{OpenTunnelConfig, OpenTunnelProvider, TunnelProvider};
pub(crate) use types::validate_route_name;
pub use types::{
    TunnelLease, TunnelStatus, generate_route_name, is_valid_profile, is_valid_route_name,
    validate_public_url,
};
