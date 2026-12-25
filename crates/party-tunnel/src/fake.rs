//! In-memory tunnel provider for tests and local UI development.

use std::sync::{Arc, Mutex, MutexGuard};

use crate::{TunnelError, TunnelLease, TunnelProvider, generate_route_name, validate_route_name};

#[derive(Debug)]
struct FakeState {
    active: Option<TunnelLease>,
    starts: usize,
    stops: usize,
    stopped_routes: Vec<String>,
    next_start_error: Option<TunnelError>,
    next_stop_error: Option<TunnelError>,
}

#[derive(Debug)]
struct FakeInner {
    hostname: String,
    state: Mutex<FakeState>,
}

/// In-memory [`TunnelProvider`] that returns deterministic `https://...fake-host.opentunnel.xyz`
/// URLs without opening sockets or spawning processes. Clones share state.
#[derive(Debug, Clone)]
pub struct FakeTunnel {
    inner: Arc<FakeInner>,
}

impl FakeTunnel {
    /// Creates an inactive fake provider.
    pub fn new() -> Self {
        Self::with_hostname("fake-host.opentunnel.xyz")
    }

    /// Creates a fake provider whose route URLs use `hostname`.
    pub fn with_hostname(hostname: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(FakeInner {
                hostname: hostname.into(),
                state: Mutex::new(FakeState {
                    active: None,
                    starts: 0,
                    stops: 0,
                    stopped_routes: Vec::new(),
                    next_start_error: None,
                    next_stop_error: None,
                }),
            }),
        }
    }

    /// Makes the next `start` call return `error`.
    pub fn fail_next_start(&self, error: TunnelError) {
        self.lock_state().next_start_error = Some(error);
    }

    /// Makes the next `stop` call return `error` after clearing the fake's active state.
    pub fn fail_next_stop(&self, error: TunnelError) {
        self.lock_state().next_stop_error = Some(error);
    }

    /// Number of `start` calls received, including failed ones.
    pub fn start_calls(&self) -> usize {
        self.lock_state().starts
    }

    /// Number of `stop` calls received, including failed ones.
    pub fn stop_calls(&self) -> usize {
        self.lock_state().stops
    }

    /// Route names passed to `stop`, in call order.
    pub fn stopped_routes(&self) -> Vec<String> {
        self.lock_state().stopped_routes.clone()
    }

    /// Whether the fake currently holds an active lease.
    pub fn is_active(&self) -> bool {
        self.lock_state().active.is_some()
    }

    fn lock_state(&self) -> MutexGuard<'_, FakeState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Default for FakeTunnel {
    fn default() -> Self {
        Self::new()
    }
}

impl TunnelProvider for FakeTunnel {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn start(&self, local_port: u16, route_name: Option<&str>) -> Result<TunnelLease, TunnelError> {
        let mut state = self.lock_state();
        state.starts += 1;
        if let Some(error) = state.next_start_error.take() {
            return Err(error);
        }
        if local_port == 0 {
            return Err(TunnelError::invalid_input(
                "local port must be between 1 and 65535",
            ));
        }
        if state.active.is_some() {
            return Err(TunnelError::AlreadyRunning);
        }
        let route_name = match route_name {
            Some(name) => {
                validate_route_name(name)?;
                name.to_owned()
            }
            None => generate_route_name(),
        };
        let host = if route_name == "@" {
            self.inner.hostname.clone()
        } else {
            format!("{route_name}.{}", self.inner.hostname)
        };
        let lease = TunnelLease::new("fake", format!("https://{host}"), route_name, local_port)?;
        state.active = Some(lease.clone());
        Ok(lease)
    }

    fn stop(&self, lease: &TunnelLease) -> Result<(), TunnelError> {
        let mut state = self.lock_state();
        if let Some(error) = state.next_stop_error.take() {
            state.active = None;
            state.stops += 1;
            state.stopped_routes.push(lease.route_name.clone());
            return Err(error);
        }
        match state.active.as_ref() {
            Some(active)
                if active.route_name == lease.route_name
                    && active.local_port == lease.local_port
                    && active.provider == lease.provider => {}
            Some(_) => {
                return Err(TunnelError::invalid_input(
                    "lease does not match the active tunnel",
                ));
            }
            None => return Err(TunnelError::NotRunning),
        }
        state.active = None;
        state.stops += 1;
        state.stopped_routes.push(lease.route_name.clone());
        Ok(())
    }
}
