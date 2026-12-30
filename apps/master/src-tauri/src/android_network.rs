//! Android default-network change bridge.
//!
//! `NetworkPlugin.kt` registers a `ConnectivityManager.NetworkCallback` and emits debounced
//! availability/transport changes; this module forwards them to Rust without blocking any UI or
//! playback thread.

#![cfg_attr(not(target_os = "android"), allow(dead_code))]

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) struct AndroidNetworkState {
    pub(crate) available: bool,
    pub(crate) transports: Vec<String>,
    pub(crate) metered: bool,
    pub(crate) validated: bool,
}

pub(crate) fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    #[cfg(target_os = "android")]
    {
        imp::plugin()
    }
    #[cfg(not(target_os = "android"))]
    {
        tauri::plugin::Builder::new("android-network").build()
    }
}

/// Starts the Android network event listener. Safe no-op on other targets.
pub(crate) fn start_listener() {
    #[cfg(target_os = "android")]
    imp::start_listener();
}

pub(crate) fn set_state_handler<F>(handler: F)
where
    F: Fn(AndroidNetworkState) + Send + Sync + 'static,
{
    #[cfg(target_os = "android")]
    imp::set_state_handler(handler);
    #[cfg(not(target_os = "android"))]
    let _ = handler;
}

#[cfg(target_os = "android")]
mod imp {
    use std::sync::{Arc, Mutex, OnceLock, mpsc};

    use serde_json::{Value, json};
    use tauri::Wry;
    use tauri::ipc::{Channel, InvokeResponseBody};
    use tauri::plugin::{Builder, PluginHandle, TauriPlugin};

    use super::AndroidNetworkState;

    type StateHandler = Arc<dyn Fn(AndroidNetworkState) + Send + Sync>;

    static HANDLE: OnceLock<Mutex<Option<PluginHandle<Wry>>>> = OnceLock::new();
    static HANDLER: OnceLock<Mutex<Option<StateHandler>>> = OnceLock::new();
    static SENDER: OnceLock<mpsc::Sender<AndroidNetworkState>> = OnceLock::new();
    static LISTENER_READY: Mutex<bool> = Mutex::new(false);

    fn handle_slot() -> &'static Mutex<Option<PluginHandle<Wry>>> {
        HANDLE.get_or_init(|| Mutex::new(None))
    }

    pub(super) fn plugin() -> TauriPlugin<Wry> {
        Builder::new("android-network")
            .setup(|_app, api| {
                let handle =
                    api.register_android_plugin("app.partyplayer.master", "NetworkPlugin")?;
                let mut guard = handle_slot()
                    .lock()
                    .map_err(|_| std::io::Error::other("android network bridge lock poisoned"))?;
                *guard = Some(handle);
                Ok(())
            })
            .build()
    }

    pub(super) fn set_state_handler<F>(handler: F)
    where
        F: Fn(AndroidNetworkState) + Send + Sync + 'static,
    {
        let slot = HANDLER.get_or_init(|| Mutex::new(None));
        if let Ok(mut guard) = slot.lock() {
            *guard = Some(Arc::new(handler));
        }
    }

    fn enqueue_state(state: AndroidNetworkState) {
        let sender = SENDER.get_or_init(|| {
            let (sender, receiver) = mpsc::channel::<AndroidNetworkState>();
            if let Err(error) = std::thread::Builder::new()
                .name("android-network-events".to_owned())
                .spawn(move || {
                    while let Ok(state) = receiver.recv() {
                        let handler = HANDLER
                            .get_or_init(|| Mutex::new(None))
                            .lock()
                            .ok()
                            .and_then(|guard| guard.as_ref().map(Arc::clone));
                        if let Some(handler) = handler {
                            handler(state);
                        }
                    }
                })
            {
                eprintln!("android network event worker failed to start: {error}");
            }
            sender
        });
        let _ = sender.send(state);
    }

    pub(super) fn start_listener() {
        if start_listener_once() {
            return;
        }
        if let Err(error) = std::thread::Builder::new()
            .name("android-network-listener".to_owned())
            .spawn(|| {
                for _ in 0..20 {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    if start_listener_once() {
                        return;
                    }
                }
                eprintln!("android network event listener did not initialize");
            })
        {
            eprintln!("android network listener retry failed to start: {error}");
        }
    }

    fn start_listener_once() -> bool {
        let Some(handle) = handle_slot()
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().cloned())
        else {
            return false;
        };
        if LISTENER_READY.lock().is_ok_and(|ready| *ready) {
            return true;
        }
        let channel: Channel<Value> = Channel::new(|body| {
            if let InvokeResponseBody::Json(json) = body {
                handle_network_event_json(&json);
            }
            Ok(())
        });
        match handle.run_mobile_plugin::<Value>("setEventListener", json!({ "handler": channel })) {
            Ok(_) => {
                if let Ok(mut ready) = LISTENER_READY.lock() {
                    *ready = true;
                }
                true
            }
            Err(_) => false,
        }
    }

    fn handle_network_event_json(json: &str) {
        let Ok(payload) = serde_json::from_str::<Value>(json) else {
            return;
        };
        if payload.get("event").and_then(Value::as_str) != Some("network") {
            return;
        }
        let available = payload
            .get("available")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let metered = payload
            .get("metered")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let validated = payload
            .get("validated")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let transports = payload
            .get("transports")
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        enqueue_state(AndroidNetworkState {
            available,
            transports,
            metered,
            validated,
        });
    }
}
