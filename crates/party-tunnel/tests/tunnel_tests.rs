use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use party_tunnel::{
    FakeTunnel, TunnelError, TunnelLease, TunnelManager, TunnelProvider, TunnelStatus,
};

fn lease_for(fake: &FakeTunnel, port: u16, name: &str) -> TunnelLease {
    match fake.start(port, Some(name)) {
        Ok(lease) => lease,
        Err(error) => panic!("fake start failed: {error}"),
    }
}

#[test]
fn manager_starts_reports_status_and_stops_idempotently() {
    let fake = FakeTunnel::new();
    let manager = TunnelManager::new(fake.clone());

    let before = manager.status();
    assert_eq!(
        before,
        TunnelStatus {
            active: false,
            public_url: None,
            provider: "fake",
            error: None,
        }
    );
    assert!(!manager.is_active());
    assert!(manager.active_lease().is_none());
    assert_eq!(manager.provider_name(), "fake");

    let lease = match manager.start(4321, Some("party")) {
        Ok(lease) => lease,
        Err(error) => panic!("start failed: {error}"),
    };
    assert_eq!(lease.public_url, "https://party.fake-host.opentunnel.xyz");
    assert_eq!(lease.route_name, "party");
    assert_eq!(lease.local_port, 4321);
    assert_eq!(lease.provider, "fake");
    assert!(manager.is_active());
    assert_eq!(manager.active_lease(), Some(lease.clone()));

    let active = manager.status();
    assert!(active.active);
    assert_eq!(
        active.public_url.as_deref(),
        Some(lease.public_url.as_str())
    );
    assert_eq!(active.provider, "fake");
    assert!(active.error.is_none());

    assert!(manager.stop().is_ok());
    assert!(fake.stop_calls() == 1);
    assert_eq!(fake.stopped_routes(), vec!["party".to_owned()]);
    assert!(!fake.is_active());
    assert!(manager.stop().is_ok());
    assert_eq!(fake.stop_calls(), 1, "second stop must not call provider");

    let stopped = manager.status();
    assert!(!stopped.active);
    assert!(stopped.public_url.is_none());
    assert!(stopped.error.is_none());
}

#[test]
fn manager_guards_single_active_lease() {
    let fake = FakeTunnel::new();
    let manager = TunnelManager::new(fake.clone());
    let first = match manager.start(4321, Some("party")) {
        Ok(lease) => lease,
        Err(error) => panic!("start failed: {error}"),
    };
    let error = match manager.start(4322, Some("other")) {
        Ok(_) => panic!("expected AlreadyRunning"),
        Err(error) => error,
    };
    assert!(matches!(error, TunnelError::AlreadyRunning));
    assert_eq!(fake.start_calls(), 1);
    assert_eq!(fake.stop_calls(), 0);
    assert_eq!(manager.active_lease(), Some(first));
    let status = manager.status();
    assert!(status.active);
    assert!(status.error.is_none());
}

#[test]
fn failed_start_sanitizes_error_and_allows_retry() {
    let fake = FakeTunnel::new();
    fake.fail_next_start(TunnelError::ProcessFailed {
        program: "opentunnel".to_owned(),
        status: Some(1),
        stderr: "join https://abc.opentunnel.xyz/#invite=SECRET token=TOPSECRET".to_owned(),
    });
    let manager = TunnelManager::new(fake.clone());

    let error = match manager.start(4321, Some("party")) {
        Ok(_) => panic!("expected failure"),
        Err(error) => error,
    };
    assert!(matches!(error, TunnelError::ProcessFailed { .. }));
    let status = manager.status();
    assert!(!status.active);
    assert!(status.public_url.is_none());
    let detail = match status.error {
        Some(detail) => detail,
        None => panic!("expected error in status"),
    };
    assert!(!detail.contains("SECRET"));
    assert!(!detail.contains("TOPSECRET"));
    assert!(!detail.contains("abc.opentunnel.xyz"));
    assert!(detail.chars().count() <= party_tunnel::MAX_DETAIL_CHARS);
    assert_eq!(fake.start_calls(), 1);
    assert_eq!(fake.stop_calls(), 0);

    let lease = match manager.start(4321, Some("party")) {
        Ok(lease) => lease,
        Err(error) => panic!("retry failed: {error}"),
    };
    assert_eq!(lease.route_name, "party");
    let status = manager.status();
    assert!(status.active);
    assert!(status.error.is_none());
}

#[test]
fn stop_failure_is_reported_and_next_stop_is_idempotent() {
    let fake = FakeTunnel::new();
    let manager = TunnelManager::new(fake.clone());
    if let Err(error) = manager.start(4321, Some("party")) {
        panic!("start failed: {error}");
    }
    fake.fail_next_stop(TunnelError::Provider {
        operation: "teardown",
        message: "token=SECRET failed".to_owned(),
    });
    let error = match manager.stop() {
        Ok(()) => panic!("expected stop failure"),
        Err(error) => error,
    };
    assert!(matches!(error, TunnelError::Provider { .. }));
    let status = manager.status();
    assert!(!status.active);
    assert!(status.public_url.is_none());
    let detail = match status.error {
        Some(detail) => detail,
        None => panic!("expected error in status"),
    };
    assert!(!detail.contains("SECRET"));
    assert_eq!(fake.stop_calls(), 1);

    assert!(manager.stop().is_ok());
    assert_eq!(fake.stop_calls(), 1);
    let status = manager.status();
    assert!(!status.active);
    let retained = match status.error {
        Some(detail) => detail,
        None => panic!("expected last failure to remain visible"),
    };
    assert!(!retained.contains("SECRET"));
}

#[test]
fn dropping_manager_stops_active_tunnel_once() {
    let fake = FakeTunnel::new();
    {
        let manager = TunnelManager::new(fake.clone());
        if let Err(error) = manager.start(4321, None) {
            panic!("start failed: {error}");
        }
        assert!(fake.is_active());
    }
    assert!(!fake.is_active());
    assert_eq!(fake.stop_calls(), 1);
    assert_eq!(fake.stopped_routes().len(), 1);
    assert_eq!(fake.stopped_routes()[0].len(), 16);
}

#[test]
fn dropping_inactive_manager_does_not_call_provider() {
    let fake = FakeTunnel::new();
    {
        let _manager = TunnelManager::new(fake.clone());
    }
    assert_eq!(fake.stop_calls(), 0);
    assert_eq!(fake.start_calls(), 0);
}

#[test]
fn manager_rejects_invalid_provider_lease_and_cleans_it_up() {
    struct InvalidProvider {
        stops: Arc<AtomicUsize>,
    }

    impl TunnelProvider for InvalidProvider {
        fn name(&self) -> &'static str {
            "invalid"
        }

        fn start(
            &self,
            local_port: u16,
            _route_name: Option<&str>,
        ) -> Result<TunnelLease, TunnelError> {
            Ok(TunnelLease {
                public_url: "http://insecure.example/#invite=SECRET".to_owned(),
                route_name: "party".to_owned(),
                local_port,
                provider: "invalid",
            })
        }

        fn stop(&self, _lease: &TunnelLease) -> Result<(), TunnelError> {
            self.stops.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    let stops = Arc::new(AtomicUsize::new(0));
    let manager = TunnelManager::new(InvalidProvider {
        stops: stops.clone(),
    });
    let error = match manager.start(4321, Some("party")) {
        Ok(_) => panic!("expected invalid URL"),
        Err(error) => error,
    };
    assert!(matches!(error, TunnelError::InvalidUrl { .. }));
    assert!(!error.to_string().contains("SECRET"));
    assert_eq!(stops.load(Ordering::SeqCst), 1);
    let status = manager.status();
    assert!(!status.active);
    assert!(status.public_url.is_none());
    assert_eq!(status.provider, "invalid");
    assert!(status.error.is_some());
}

#[test]
fn manager_status_serializes_with_serde() {
    let status = TunnelStatus {
        active: true,
        public_url: Some("https://party.fake-host.opentunnel.xyz".to_owned()),
        provider: "opentunnel",
        error: Some("bounded detail".to_owned()),
    };
    let value = match serde_json::to_value(&status) {
        Ok(value) => value,
        Err(error) => panic!("serialization failed: {error}"),
    };
    assert_eq!(
        value,
        serde_json::json!({
            "active": true,
            "public_url": "https://party.fake-host.opentunnel.xyz",
            "provider": "opentunnel",
            "error": "bounded detail",
        })
    );
}

#[test]
fn lease_constructor_validates_public_url() {
    assert!(TunnelLease::new("opentunnel", "https://ok.opentunnel.xyz", "party", 80).is_ok());
    let error = match TunnelLease::new("opentunnel", "http://bad.opentunnel.xyz", "party", 80) {
        Ok(_) => panic!("expected invalid URL"),
        Err(error) => error,
    };
    assert!(matches!(error, TunnelError::InvalidUrl { .. }));
}

#[test]
fn fake_tunnel_behaves_like_a_provider() {
    let fake = FakeTunnel::with_hostname("demo.opentunnel.xyz");
    let lease = lease_for(&fake, 3000, "@");
    assert_eq!(lease.public_url, "https://demo.opentunnel.xyz");
    assert_eq!(fake.start_calls(), 1);
    assert!(fake.is_active());
    if let Err(error) = fake.stop(&lease) {
        panic!("stop failed: {error}");
    }
    assert_eq!(fake.stop_calls(), 1);
    assert_eq!(fake.stopped_routes(), vec!["@".to_owned()]);
    assert!(matches!(fake.stop(&lease), Err(TunnelError::NotRunning)));
}
