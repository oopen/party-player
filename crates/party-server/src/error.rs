//! Error type for the guest server.

use thiserror::Error;

/// Errors returned while starting or preparing the guest server.
#[derive(Debug, Error)]
pub enum ServerError {
    /// The TCP listener could not be bound or configured.
    #[error("failed to bind guest server listener: {0}")]
    Bind(#[source] std::io::Error),

    /// The background runtime or server thread could not be started.
    #[error("failed to start guest server runtime: {0}")]
    Runtime(String),

    /// The invitation QR code could not be generated.
    #[error("failed to generate invite QR code: {0}")]
    Qr(String),

    /// Secure random bytes could not be generated for an invite token or session id.
    #[error("failed to generate secure random data: {0}")]
    Random(String),

    /// The configuration is invalid.
    #[error("invalid guest server configuration: {0}")]
    Config(String),

    /// Persisted server state could not be written.
    #[error("failed to persist guest server state: {0}")]
    State(String),
}
