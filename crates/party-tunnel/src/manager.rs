//! Single-lease tunnel lifecycle manager.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::{
    TunnelError, TunnelLease, TunnelProvider, TunnelStatus, is_valid_route_name, sanitize_detail,
    validate_public_url,
};

struct ManagerState {
    lease: Option<TunnelLease>,
    error: Option<String>,
    starting: bool,
}

/// Owns the single active tunnel lease for the Master app.
///
/// `start` refuses a second tunnel while one is active or starting, `stop` is idempotent, and
/// dropping the manager stops the active tunnel on a best-effort basis. Status reads never wait
/// for an in-flight start or stop.
pub struct TunnelManager {
    provider: Arc<dyn TunnelProvider>,
    operation: Mutex<()>,
    state: Mutex<ManagerState>,
}

impl TunnelManager {
    /// Creates a manager that owns `provider`.
    pub fn new(provider: impl TunnelProvider + 'static) -> Self {
        Self::with_provider(Arc::new(provider))
    }

    /// Creates a manager sharing an existing provider handle.
    pub fn with_provider(provider: Arc<dyn TunnelProvider>) -> Self {
        Self {
            provider,
            operation: Mutex::new(()),
            state: Mutex::new(ManagerState {
                lease: None,
                error: None,
                starting: false,
            }),
        }
    }

    /// Configures the provider's persisted storage directory before the tunnel starts.
    ///
    /// Used on Android to keep OpenTunnel identity files inside the app data directory instead
    /// of the unwritable XDG fallback.
    pub fn set_storage_dir(&self, dir: &Path) {
        self.provider.set_storage_dir(dir);
    }

    /// Provider name reported in status snapshots.
    pub fn provider_name(&self) -> &'static str {
        self.provider.name()
    }

    /// Starts a tunnel for `127.0.0.1:local_port`, or returns [`TunnelError::AlreadyRunning`].
    pub fn start(
        &self,
        local_port: u16,
        route_name: Option<&str>,
    ) -> Result<TunnelLease, TunnelError> {
        let _operation = self.lock_operation();
        {
            let mut state = self.lock_state();
            if state.lease.is_some() || state.starting {
                return Err(TunnelError::AlreadyRunning);
            }
            state.starting = true;
            state.error = None;
        }

        let result = self.provider.start(local_port, route_name);
        let mut state = self.lock_state();
        state.starting = false;
        match result {
            Ok(lease) => match validate_lease(self.provider.name(), local_port, lease.clone()) {
                Ok(lease) => {
                    state.lease = Some(lease.clone());
                    state.error = None;
                    Ok(lease)
                }
                Err(error) => {
                    drop(state);
                    let _ = self.provider.stop(&lease);
                    let mut state = self.lock_state();
                    state.error = Some(sanitize_detail(&error.to_string()));
                    Err(error)
                }
            },
            Err(error) => {
                state.error = Some(sanitize_detail(&error.to_string()));
                Err(error)
            }
        }
    }

    /// Stops the active tunnel. Calling this with no active tunnel is a successful no-op.
    pub fn stop(&self) -> Result<(), TunnelError> {
        let _operation = self.lock_operation();
        let lease = {
            let mut state = self.lock_state();
            state.lease.take()
        };
        let Some(lease) = lease else {
            return Ok(());
        };
        match self.provider.stop(&lease) {
            Ok(()) | Err(TunnelError::NotRunning) => {
                let mut state = self.lock_state();
                state.error = None;
                Ok(())
            }
            Err(error) => {
                let mut state = self.lock_state();
                state.error = Some(sanitize_detail(&error.to_string()));
                Err(error)
            }
        }
    }

    /// Returns a snapshot for the Host UI and Party Doctor.
    pub fn status(&self) -> TunnelStatus {
        let state = self.lock_state();
        TunnelStatus {
            active: state.lease.is_some(),
            public_url: state.lease.as_ref().map(|lease| lease.public_url.clone()),
            provider: self.provider.name(),
            error: state.error.clone(),
        }
    }

    /// Returns a copy of the active lease, if any.
    pub fn active_lease(&self) -> Option<TunnelLease> {
        self.lock_state().lease.clone()
    }

    /// Whether a lease is currently active.
    pub fn is_active(&self) -> bool {
        self.lock_state().lease.is_some()
    }

    fn lock_operation(&self) -> MutexGuard<'_, ()> {
        self.operation
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_state(&self) -> MutexGuard<'_, ManagerState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Drop for TunnelManager {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn validate_lease(
    provider_name: &'static str,
    local_port: u16,
    mut lease: TunnelLease,
) -> Result<TunnelLease, TunnelError> {
    if lease.provider != provider_name {
        return Err(TunnelError::invalid_input(
            "provider returned a lease for another provider",
        ));
    }
    if lease.local_port != local_port {
        return Err(TunnelError::invalid_input(
            "provider returned a lease for another local port",
        ));
    }
    if !is_valid_route_name(&lease.route_name) {
        return Err(TunnelError::invalid_input(
            "provider returned an invalid route name",
        ));
    }
    lease.public_url = validate_public_url(&lease.public_url)?;
    Ok(lease)
}
