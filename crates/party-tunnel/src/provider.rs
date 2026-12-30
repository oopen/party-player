//! `TunnelProvider` abstraction and the embedded OpenTunnel implementation.
//!
//! The official `opentunnel` crate is asynchronous and long-lived: `Client::ensure` provisions
//! or refreshes the profile identity, `Client::connect` starts a bridge forwarding a set of
//! routes, and `Tunnel` keeps reconnecting until dropped or closed. This module owns a private
//! Tokio runtime per active tunnel and wraps those calls in the synchronous provider interface.
//! The crate calls sit behind [`TunnelConnector`] so unit tests never touch the network.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use opentunnel::{Client, Route, Routes, Tunnel};

use crate::{
    TunnelError, TunnelLease, generate_route_name, validate_public_url, validate_route_name,
};

/// Provider name reported for embedded OpenTunnel tunnels.
pub const OPENTUNNEL_PROVIDER_NAME: &str = "opentunnel";

/// Default provisioning bound: first-use certificate issuance can take a while, but must end.
pub const DEFAULT_PROVISION_TIMEOUT: Duration = Duration::from_secs(180);
/// Default bound for the bridge to attach and claim its route.
pub const DEFAULT_ATTACH_TIMEOUT: Duration = Duration::from_secs(30);
/// Default bound for graceful teardown before dropping the tunnel handle.
pub const DEFAULT_STOP_TIMEOUT: Duration = Duration::from_secs(5);

/// Configuration for [`OpenTunnelProvider`].
#[derive(Debug, Clone)]
pub struct OpenTunnelConfig {
    /// OpenTunnel profile name. Each profile owns one tunnel hostname.
    pub profile: String,
    /// Bound for `Client::ensure` (identity load/provisioning/certificate renewal).
    pub provision_timeout: Duration,
    /// Bound for the first bridge attach and route claim.
    pub attach_timeout: Duration,
    /// Bound for graceful bridge teardown.
    pub stop_timeout: Duration,
}

impl Default for OpenTunnelConfig {
    fn default() -> Self {
        Self {
            profile: "default".to_owned(),
            provision_timeout: DEFAULT_PROVISION_TIMEOUT,
            attach_timeout: DEFAULT_ATTACH_TIMEOUT,
            stop_timeout: DEFAULT_STOP_TIMEOUT,
        }
    }
}

impl OpenTunnelConfig {
    fn validate(&self) -> Result<(), TunnelError> {
        if !crate::is_valid_profile(&self.profile) {
            return Err(TunnelError::invalid_input(
                "OpenTunnel profile must be a lowercase DNS label",
            ));
        }
        if self.provision_timeout.is_zero()
            || self.attach_timeout.is_zero()
            || self.stop_timeout.is_zero()
        {
            return Err(TunnelError::invalid_input(
                "OpenTunnel timeouts must be greater than zero",
            ));
        }
        Ok(())
    }
}

/// A remote-exposure provider that forwards a local TCP port to a public HTTPS/WSS URL.
pub trait TunnelProvider: Send + Sync {
    /// Stable provider name reported in leases and status.
    fn name(&self) -> &'static str;

    /// Starts a tunnel from `https://...` to `127.0.0.1:local_port`.
    ///
    /// When `route_name` is `None`, the provider generates an unguessable route name.
    fn start(&self, local_port: u16, route_name: Option<&str>) -> Result<TunnelLease, TunnelError>;

    /// Stops the tunnel described by `lease`. Providers reject leases that do not match their
    /// active tunnel and return [`TunnelError::NotRunning`] when nothing is active.
    fn stop(&self, lease: &TunnelLease) -> Result<(), TunnelError>;

    /// Overrides the directory used for persisted provider identity/state.
    ///
    /// Mobile platforms have no writable XDG home; callers pass the app data directory before
    /// starting a tunnel. Providers with nothing to persist may keep the default no-op.
    fn set_storage_dir(&self, _dir: &Path) {}
}

/// Arguments passed from the provider to a connector implementation.
pub(crate) struct ConnectRequest<'a> {
    pub profile: &'a str,
    pub route_name: &'a str,
    pub target: &'a str,
    pub provision_timeout: Duration,
    pub attach_timeout: Duration,
    pub stop_timeout: Duration,
}

/// A connected tunnel session owned by a provider.
pub(crate) trait TunnelSession: Send {
    fn public_url(&self) -> &str;
    fn close(self: Box<Self>) -> Result<(), TunnelError>;
}

/// Starts and closes tunnel sessions. The production implementation wraps the `opentunnel`
/// crate; tests substitute an in-memory implementation.
pub(crate) trait TunnelConnector: Send + Sync {
    fn connect(&self, request: &ConnectRequest<'_>) -> Result<Box<dyn TunnelSession>, TunnelError>;

    fn set_storage_dir(&self, _dir: &Path) {}
}

/// Embedded OpenTunnel provider backed by the official `opentunnel` crate.
pub struct OpenTunnelProvider {
    config: OpenTunnelConfig,
    connector: Arc<dyn TunnelConnector>,
    active: Mutex<Option<ActiveTunnel>>,
}

struct ActiveTunnel {
    lease: TunnelLease,
    session: Box<dyn TunnelSession>,
}

impl OpenTunnelProvider {
    /// Creates a provider using the default profile (`default`) and bounded timeouts.
    pub fn new() -> Self {
        Self::with_config(OpenTunnelConfig::default())
    }

    /// Creates a provider with a custom profile and timeout bounds.
    pub fn with_config(config: OpenTunnelConfig) -> Self {
        Self::with_connector(config, Arc::new(CrateConnector::new()))
    }

    pub(crate) fn with_connector(
        config: OpenTunnelConfig,
        connector: Arc<dyn TunnelConnector>,
    ) -> Self {
        Self {
            config,
            connector,
            active: Mutex::new(None),
        }
    }

    /// Returns the configuration this provider was built with.
    pub fn config(&self) -> &OpenTunnelConfig {
        &self.config
    }

    fn lock_active(&self) -> MutexGuard<'_, Option<ActiveTunnel>> {
        self.active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Default for OpenTunnelProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for OpenTunnelProvider {
    fn drop(&mut self) {
        let active = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(active) = active {
            let _ = active.session.close();
        }
    }
}

impl TunnelProvider for OpenTunnelProvider {
    fn name(&self) -> &'static str {
        OPENTUNNEL_PROVIDER_NAME
    }

    fn start(&self, local_port: u16, route_name: Option<&str>) -> Result<TunnelLease, TunnelError> {
        if local_port == 0 {
            return Err(TunnelError::invalid_input(
                "local port must be between 1 and 65535",
            ));
        }
        self.config.validate()?;
        let route_name = match route_name {
            Some(name) => {
                validate_route_name(name)?;
                name.to_owned()
            }
            None => generate_route_name(),
        };
        let mut guard = self.lock_active();
        if guard.is_some() {
            return Err(TunnelError::AlreadyRunning);
        }
        let target = format!("127.0.0.1:{local_port}");
        let request = ConnectRequest {
            profile: &self.config.profile,
            route_name: &route_name,
            target: &target,
            provision_timeout: self.config.provision_timeout,
            attach_timeout: self.config.attach_timeout,
            stop_timeout: self.config.stop_timeout,
        };
        let session = self.connector.connect(&request)?;
        let lease = match validate_public_url(session.public_url()) {
            Ok(public_url) => TunnelLease {
                public_url,
                route_name,
                local_port,
                provider: OPENTUNNEL_PROVIDER_NAME,
            },
            Err(error) => {
                let _ = session.close();
                return Err(error);
            }
        };
        *guard = Some(ActiveTunnel {
            lease: lease.clone(),
            session,
        });
        Ok(lease)
    }

    fn stop(&self, lease: &TunnelLease) -> Result<(), TunnelError> {
        let mut guard = self.lock_active();
        let Some(active) = guard.take() else {
            return Err(TunnelError::NotRunning);
        };
        if active.lease.route_name != lease.route_name
            || active.lease.local_port != lease.local_port
        {
            *guard = Some(active);
            return Err(TunnelError::invalid_input(
                "lease does not match the active tunnel",
            ));
        }
        drop(guard);
        active.session.close()
    }

    fn set_storage_dir(&self, dir: &Path) {
        self.connector.set_storage_dir(dir);
    }
}

struct CrateConnector {
    client: OnceLock<Client>,
    storage_dir: Mutex<Option<PathBuf>>,
}

impl CrateConnector {
    fn new() -> Self {
        Self {
            client: OnceLock::new(),
            storage_dir: Mutex::new(None),
        }
    }

    #[cfg(test)]
    fn with_client(client: Client) -> Self {
        let cell = OnceLock::new();
        let _ = cell.set(client);
        Self {
            client: cell,
            storage_dir: Mutex::new(None),
        }
    }

    fn build_client(&self) -> Client {
        let storage_dir = self
            .storage_dir
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        match storage_dir {
            Some(dir) => Client::new(opentunnel::ClientOptions {
                storage: Some(opentunnel::Storage::at(dir)),
                ..opentunnel::ClientOptions::default()
            }),
            None => Client::default(),
        }
    }
}

struct CrateSession {
    tunnel: Option<Tunnel>,
    runtime: Option<tokio::runtime::Runtime>,
    public_url: String,
    stop_timeout: Duration,
}

impl CrateSession {
    fn shutdown(&mut self) -> Result<(), TunnelError> {
        let Some(tunnel) = self.tunnel.take() else {
            return Ok(());
        };
        let Some(runtime) = self.runtime.as_ref() else {
            return Ok(());
        };
        let timeout = self.stop_timeout;
        let outcome = run_on_runtime(runtime, async move {
            match tokio::time::timeout(timeout, tunnel.close()).await {
                Ok(Ok(())) => Ok(()),
                Ok(Err(error)) => Err(TunnelError::provider("teardown", &error.to_string())),
                Err(_) => Err(TunnelError::Timeout {
                    operation: "bridge teardown",
                    after: timeout,
                }),
            }
        });
        // The tunnel task has stopped; now the runtime can go away.
        self.runtime.take();
        match outcome {
            Ok(result) => result,
            Err(error) => Err(error),
        }
    }
}

impl TunnelSession for CrateSession {
    fn public_url(&self) -> &str {
        &self.public_url
    }

    fn close(mut self: Box<Self>) -> Result<(), TunnelError> {
        self.shutdown()
    }
}

impl Drop for CrateSession {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

impl TunnelConnector for CrateConnector {
    fn set_storage_dir(&self, dir: &Path) {
        if self.client.get().is_some() {
            return;
        }
        *self
            .storage_dir
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(dir.to_path_buf());
    }

    fn connect(&self, request: &ConnectRequest<'_>) -> Result<Box<dyn TunnelSession>, TunnelError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("party-tunnel")
            .enable_all()
            .build()
            .map_err(TunnelError::Io)?;
        let stop_timeout = request.stop_timeout;
        let prepared = run_on_runtime(&runtime, async {
            let client = self.client.get_or_init(|| self.build_client());
            let identity = match tokio::time::timeout(
                request.provision_timeout,
                client.ensure(request.profile),
            )
            .await
            {
                Ok(Ok(identity)) => identity,
                Ok(Err(error)) => {
                    return Err(TunnelError::provider("provisioning", &error.to_string()));
                }
                Err(_) => {
                    return Err(TunnelError::Timeout {
                        operation: "tunnel provisioning",
                        after: request.provision_timeout,
                    });
                }
            };
            let route = Route::new(request.target.to_owned());
            if let Err(reason) = route.validate(request.route_name) {
                return Err(TunnelError::invalid_input(reason));
            }
            let mut routes = Routes::new();
            routes.insert(request.route_name.to_owned(), route);
            let tunnel = match client.connect(request.profile, routes) {
                Ok(tunnel) => tunnel,
                Err(error) => {
                    return Err(TunnelError::provider("bridge start", &error.to_string()));
                }
            };
            match tokio::time::timeout(request.attach_timeout, tunnel.ready()).await {
                Ok(Ok(())) => {
                    let public_url = public_url_for(&identity.hostname, request.route_name)?;
                    Ok((tunnel, public_url))
                }
                Ok(Err(error)) => {
                    let failure = TunnelError::provider("bridge attach", &error.to_string());
                    let _ = tokio::time::timeout(stop_timeout, tunnel.close()).await;
                    Err(failure)
                }
                Err(_) => {
                    let _ = tokio::time::timeout(stop_timeout, tunnel.close()).await;
                    Err(TunnelError::Timeout {
                        operation: "bridge attach",
                        after: request.attach_timeout,
                    })
                }
            }
        });
        let (tunnel, public_url) = prepared??;
        Ok(Box::new(CrateSession {
            tunnel: Some(tunnel),
            runtime: Some(runtime),
            public_url,
            stop_timeout,
        }))
    }
}

/// Runs a Tokio future on `runtime`, moving to a fresh OS thread when the caller is already
/// inside an async runtime (Tokio forbids nested `block_on`).
fn run_on_runtime<F, T>(runtime: &tokio::runtime::Runtime, future: F) -> Result<T, TunnelError>
where
    F: Future<Output = T> + Send,
    T: Send,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::scope(|scope| {
            scope
                .spawn(move || runtime.block_on(future))
                .join()
                .map_err(|_| TunnelError::provider("runtime", "OpenTunnel worker thread panicked"))
        })
    } else {
        Ok(runtime.block_on(future))
    }
}

fn public_url_for(hostname: &str, route_name: &str) -> Result<String, TunnelError> {
    let hostname = hostname.trim();
    if hostname.is_empty()
        || hostname.chars().any(|character| {
            !(character.is_ascii_alphanumeric() || character == '-' || character == '.')
        })
    {
        return Err(TunnelError::InvalidUrl {
            reason: "tunnel hostname is not a valid DNS name".to_owned(),
        });
    }
    let host = if route_name == "@" {
        hostname.to_owned()
    } else {
        format!("{route_name}.{hostname}")
    };
    validate_public_url(&format!("https://{host}"))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[derive(Debug, Clone)]
    struct RecordedRequest {
        profile: String,
        route_name: String,
        target: String,
        provision_timeout: Duration,
        attach_timeout: Duration,
        stop_timeout: Duration,
    }

    #[derive(Default)]
    struct FakeConnectorInner {
        requests: Vec<RecordedRequest>,
        next_error: Option<TunnelError>,
        next_url: Option<String>,
        last_closed: Option<Arc<AtomicBool>>,
        close_calls: usize,
    }

    #[derive(Clone, Default)]
    struct FakeConnector {
        inner: Arc<Mutex<FakeConnectorInner>>,
    }

    impl FakeConnector {
        fn set_next_error(&self, error: TunnelError) {
            self.lock().next_error = Some(error);
        }

        fn set_next_url(&self, url: &str) {
            self.lock().next_url = Some(url.to_owned());
        }

        fn lock(&self) -> MutexGuard<'_, FakeConnectorInner> {
            self.inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
        }

        fn requests(&self) -> Vec<RecordedRequest> {
            self.lock().requests.clone()
        }

        fn close_calls(&self) -> usize {
            self.lock().close_calls
        }

        fn last_closed(&self) -> Option<Arc<AtomicBool>> {
            self.lock().last_closed.clone()
        }
    }

    struct FakeSession {
        url: String,
        closed: Arc<AtomicBool>,
        connector: FakeConnector,
    }

    impl TunnelSession for FakeSession {
        fn public_url(&self) -> &str {
            &self.url
        }

        fn close(self: Box<Self>) -> Result<(), TunnelError> {
            self.closed.store(true, Ordering::SeqCst);
            self.connector.lock().close_calls += 1;
            Ok(())
        }
    }

    impl TunnelConnector for FakeConnector {
        fn connect(
            &self,
            request: &ConnectRequest<'_>,
        ) -> Result<Box<dyn TunnelSession>, TunnelError> {
            let mut inner = self.lock();
            inner.requests.push(RecordedRequest {
                profile: request.profile.to_owned(),
                route_name: request.route_name.to_owned(),
                target: request.target.to_owned(),
                provision_timeout: request.provision_timeout,
                attach_timeout: request.attach_timeout,
                stop_timeout: request.stop_timeout,
            });
            if let Some(error) = inner.next_error.take() {
                return Err(error);
            }
            let url = inner.next_url.take().unwrap_or_else(|| {
                let host = if request.route_name == "@" {
                    "fake-host.opentunnel.xyz".to_owned()
                } else {
                    format!("{}.fake-host.opentunnel.xyz", request.route_name)
                };
                format!("https://{host}")
            });
            let closed = Arc::new(AtomicBool::new(false));
            inner.last_closed = Some(closed.clone());
            drop(inner);
            Ok(Box::new(FakeSession {
                url,
                closed,
                connector: self.clone(),
            }))
        }
    }

    fn provider(connector: &FakeConnector) -> OpenTunnelProvider {
        let config = OpenTunnelConfig {
            profile: "party-player".to_owned(),
            provision_timeout: Duration::from_secs(11),
            attach_timeout: Duration::from_secs(7),
            stop_timeout: Duration::from_secs(3),
        };
        OpenTunnelProvider::with_connector(config, Arc::new(connector.clone()))
    }

    #[test]
    fn starts_tunnel_with_validated_lease_and_expected_request() {
        let connector = FakeConnector::default();
        let provider = provider(&connector);
        let lease = match provider.start(4321, Some("party")) {
            Ok(lease) => lease,
            Err(error) => panic!("start failed: {error}"),
        };
        assert_eq!(lease.public_url, "https://party.fake-host.opentunnel.xyz");
        assert_eq!(lease.route_name, "party");
        assert_eq!(lease.local_port, 4321);
        assert_eq!(lease.provider, OPENTUNNEL_PROVIDER_NAME);
        let requests = connector.requests();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        assert_eq!(request.profile, "party-player");
        assert_eq!(request.route_name, "party");
        assert_eq!(request.target, "127.0.0.1:4321");
        assert_eq!(request.provision_timeout, Duration::from_secs(11));
        assert_eq!(request.attach_timeout, Duration::from_secs(7));
        assert_eq!(request.stop_timeout, Duration::from_secs(3));
    }

    #[test]
    fn uses_random_route_name_when_none_is_given() {
        let connector = FakeConnector::default();
        let provider = provider(&connector);
        let lease = match provider.start(4321, None) {
            Ok(lease) => lease,
            Err(error) => panic!("start failed: {error}"),
        };
        assert_eq!(lease.route_name.len(), 16);
        assert!(crate::is_valid_route_name(&lease.route_name));
        assert_eq!(
            lease.public_url,
            format!("https://{}.fake-host.opentunnel.xyz", lease.route_name)
        );
        assert_eq!(connector.requests()[0].route_name, lease.route_name);
    }

    #[test]
    fn root_route_uses_bare_hostname() {
        let connector = FakeConnector::default();
        let provider = provider(&connector);
        let lease = match provider.start(4321, Some("@")) {
            Ok(lease) => lease,
            Err(error) => panic!("start failed: {error}"),
        };
        assert_eq!(lease.public_url, "https://fake-host.opentunnel.xyz");
    }

    #[test]
    fn rejects_invalid_requests_without_calling_connector() {
        let connector = FakeConnector::default();
        let provider = provider(&connector);
        for (port, name) in [
            (0, Some("party")),
            (4321, Some("Bad Name")),
            (4321, Some("")),
        ] {
            let error = match provider.start(port, name) {
                Ok(_) => panic!("expected rejection for port {port} name {name:?}"),
                Err(error) => error,
            };
            assert!(matches!(error, TunnelError::InvalidInput { .. }));
        }
        assert!(connector.requests().is_empty());
    }

    #[test]
    fn rejects_invalid_profile_and_zero_timeouts_before_network() {
        let connector = FakeConnector::default();
        let config = OpenTunnelConfig {
            profile: "Not Valid".to_owned(),
            ..OpenTunnelConfig::default()
        };
        let provider = OpenTunnelProvider::with_connector(config, Arc::new(connector.clone()));
        let error = match provider.start(4321, Some("party")) {
            Ok(_) => panic!("expected invalid profile"),
            Err(error) => error,
        };
        assert!(matches!(error, TunnelError::InvalidInput { .. }));

        let config = OpenTunnelConfig {
            attach_timeout: Duration::ZERO,
            ..OpenTunnelConfig::default()
        };
        let provider = OpenTunnelProvider::with_connector(config, Arc::new(connector.clone()));
        let error = match provider.start(4321, Some("party")) {
            Ok(_) => panic!("expected invalid timeout"),
            Err(error) => error,
        };
        assert!(matches!(error, TunnelError::InvalidInput { .. }));
        assert!(connector.requests().is_empty());
    }

    #[test]
    fn rejects_non_https_session_url_and_closes_session() {
        let connector = FakeConnector::default();
        connector.set_next_url("http://party.fake-host.opentunnel.xyz/#invite=SECRET");
        let provider = provider(&connector);
        let error = match provider.start(4321, Some("party")) {
            Ok(_) => panic!("expected invalid URL"),
            Err(error) => error,
        };
        assert!(matches!(error, TunnelError::InvalidUrl { .. }));
        assert!(!error.to_string().contains("SECRET"));
        assert_eq!(connector.close_calls(), 1);
        let closed = connector.last_closed();
        assert!(closed.is_some_and(|flag| flag.load(Ordering::SeqCst)));
        assert!(provider.lock_active().is_none());
    }

    #[test]
    fn backend_failure_is_returned_without_retaining_active_state() {
        let connector = FakeConnector::default();
        connector.set_next_error(TunnelError::provider(
            "provisioning",
            "request failed token=SECRET",
        ));
        let provider = provider(&connector);
        let error = match provider.start(4321, Some("party")) {
            Ok(_) => panic!("expected failure"),
            Err(error) => error,
        };
        assert!(matches!(error, TunnelError::Provider { .. }));
        assert!(!error.to_string().contains("SECRET"));
        assert!(provider.lock_active().is_none());

        let lease = match provider.start(4321, Some("party")) {
            Ok(lease) => lease,
            Err(error) => panic!("retry failed: {error}"),
        };
        assert_eq!(connector.requests().len(), 2);
        assert!(provider.stop(&lease).is_ok());
    }

    #[test]
    fn backend_timeout_is_propagated_and_releases_provider() {
        let connector = FakeConnector::default();
        connector.set_next_error(TunnelError::Timeout {
            operation: "tunnel provisioning",
            after: Duration::from_secs(1),
        });
        let provider = provider(&connector);
        let error = match provider.start(4321, Some("party")) {
            Ok(_) => panic!("expected timeout"),
            Err(error) => error,
        };
        assert!(matches!(error, TunnelError::Timeout { .. }));
        assert!(provider.lock_active().is_none());
    }

    #[test]
    fn stop_closes_session_and_is_not_running_afterwards() {
        let connector = FakeConnector::default();
        let provider = provider(&connector);
        let lease = match provider.start(4321, Some("party")) {
            Ok(lease) => lease,
            Err(error) => panic!("start failed: {error}"),
        };
        assert!(provider.stop(&lease).is_ok());
        assert_eq!(connector.close_calls(), 1);
        let closed = connector.last_closed();
        assert!(closed.is_some_and(|flag| flag.load(Ordering::SeqCst)));
        let error = match provider.stop(&lease) {
            Ok(()) => panic!("expected NotRunning"),
            Err(error) => error,
        };
        assert!(matches!(error, TunnelError::NotRunning));
        assert_eq!(connector.close_calls(), 1);
    }

    #[test]
    fn stop_rejects_mismatched_lease_and_keeps_tunnel() {
        let connector = FakeConnector::default();
        let provider = provider(&connector);
        let lease = match provider.start(4321, Some("party")) {
            Ok(lease) => lease,
            Err(error) => panic!("start failed: {error}"),
        };
        let mut other = lease.clone();
        other.route_name = "other".to_owned();
        let error = match provider.stop(&other) {
            Ok(()) => panic!("expected mismatch"),
            Err(error) => error,
        };
        assert!(matches!(error, TunnelError::InvalidInput { .. }));
        assert!(provider.lock_active().is_some());
        assert!(provider.stop(&lease).is_ok());
    }

    #[test]
    fn second_start_returns_already_running() {
        let connector = FakeConnector::default();
        let provider = provider(&connector);
        let first = match provider.start(4321, Some("party")) {
            Ok(lease) => lease,
            Err(error) => panic!("start failed: {error}"),
        };
        let error = match provider.start(4322, Some("other")) {
            Ok(_) => panic!("expected AlreadyRunning"),
            Err(error) => error,
        };
        assert!(matches!(error, TunnelError::AlreadyRunning));
        assert_eq!(connector.requests().len(), 1);
        assert!(provider.stop(&first).is_ok());
    }

    #[test]
    fn drop_closes_active_session() {
        let connector = FakeConnector::default();
        let closed = {
            let provider = provider(&connector);
            let lease = match provider.start(4321, Some("party")) {
                Ok(lease) => lease,
                Err(error) => panic!("start failed: {error}"),
            };
            assert_eq!(lease.route_name, "party");
            connector.last_closed()
        };
        assert_eq!(connector.close_calls(), 1);
        assert!(closed.is_some_and(|flag| flag.load(Ordering::SeqCst)));
    }

    #[test]
    fn crate_connector_times_out_against_unresponsive_api() {
        let listener = match std::net::TcpListener::bind("127.0.0.1:0") {
            Ok(listener) => listener,
            Err(error) => panic!("bind failed: {error}"),
        };
        let address = match listener.local_addr() {
            Ok(address) => address,
            Err(error) => panic!("local_addr failed: {error}"),
        };
        let api = match format!("http://{address}").parse() {
            Ok(url) => url,
            Err(error) => panic!("url parse failed: {error}"),
        };
        let directory = match tempfile::tempdir() {
            Ok(directory) => directory,
            Err(error) => panic!("tempdir failed: {error}"),
        };
        let client = Client::new(opentunnel::ClientOptions {
            api: Some(api),
            storage: Some(opentunnel::Storage::at(directory.path())),
            ca_cert: None,
        });
        let config = OpenTunnelConfig {
            profile: "party-player".to_owned(),
            provision_timeout: Duration::from_millis(150),
            attach_timeout: Duration::from_millis(150),
            stop_timeout: Duration::from_millis(150),
        };
        let provider = OpenTunnelProvider::with_connector(
            config,
            Arc::new(CrateConnector::with_client(client)),
        );
        let error = match provider.start(4321, Some("party")) {
            Ok(_) => panic!("expected timeout"),
            Err(error) => error,
        };
        assert!(matches!(error, TunnelError::Timeout { .. }));
        assert!(provider.lock_active().is_none());
        drop(listener);
    }

    #[test]
    fn storage_dir_override_is_used_by_embedded_client() {
        let directory = tempfile::tempdir().expect("tempdir");
        let connector = CrateConnector::new();
        connector.set_storage_dir(directory.path());
        let client = connector.build_client();
        assert_eq!(client.storage().root(), directory.path());
    }

    #[test]
    fn public_url_for_validates_hostname() {
        assert_eq!(
            public_url_for("abc.opentunnel.xyz", "party")
                .ok()
                .as_deref(),
            Some("https://party.abc.opentunnel.xyz")
        );
        assert_eq!(
            public_url_for("abc.opentunnel.xyz", "@").ok().as_deref(),
            Some("https://abc.opentunnel.xyz")
        );
        for bad in ["", "bad host", "bad/host", "https://host"] {
            let error = match public_url_for(bad, "party") {
                Ok(url) => panic!("expected rejection for {bad:?}, got {url}"),
                Err(error) => error,
            };
            assert!(matches!(error, TunnelError::InvalidUrl { .. }));
        }
    }
}
