//! Android `ACTION_SEND` share intake bridge for spec 026 FR-002.
//!
//! `MainActivity` hands incoming text/plain share intents to `SharePlugin`, which keeps the
//! latest shared text until Rust drains it through `take_shared_url`. Other targets are safe
//! no-ops returning `None`.

#![cfg_attr(not(target_os = "android"), allow(dead_code))]

/// Registers the Android share intake plugin. A no-op on desktop.
pub(crate) fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    #[cfg(target_os = "android")]
    {
        imp::plugin()
    }
    #[cfg(not(target_os = "android"))]
    {
        tauri::plugin::Builder::new("android-share").build()
    }
}

/// Returns and clears the pending shared text/URL on Android. Always `None` elsewhere.
pub(crate) fn take_shared_url() -> Option<String> {
    #[cfg(target_os = "android")]
    {
        imp::take_shared_url()
    }
    #[cfg(not(target_os = "android"))]
    {
        None
    }
}

#[cfg(target_os = "android")]
mod imp {
    use std::sync::{Mutex, OnceLock};

    use serde::Deserialize;
    use serde_json::json;
    use tauri::Wry;
    use tauri::plugin::{Builder, PluginHandle, TauriPlugin};

    static HANDLE: OnceLock<Mutex<Option<PluginHandle<Wry>>>> = OnceLock::new();

    fn handle_slot() -> &'static Mutex<Option<PluginHandle<Wry>>> {
        HANDLE.get_or_init(|| Mutex::new(None))
    }

    pub(super) fn plugin() -> TauriPlugin<Wry> {
        Builder::new("android-share")
            .setup(|_app, api| {
                let handle =
                    api.register_android_plugin("app.partyplayer.master", "SharePlugin")?;
                let mut guard = handle_slot()
                    .lock()
                    .map_err(|_| std::io::Error::other("android share bridge lock poisoned"))?;
                *guard = Some(handle);
                Ok(())
            })
            .build()
    }

    #[derive(Debug, Deserialize)]
    struct TakeSharedUrlResponse {
        #[serde(default)]
        url: Option<String>,
    }

    pub(super) fn take_shared_url() -> Option<String> {
        let handle = handle_slot()
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().cloned())?;
        let response: TakeSharedUrlResponse =
            handle.run_mobile_plugin("takeSharedUrl", json!({})).ok()?;
        response
            .url
            .map(|url| url.trim().to_owned())
            .filter(|url| !url.is_empty())
    }
}
