//! Android APK installer bridge.
//!
//! The Rust side downloads and verifies the APK; this mobile plugin forwards the verified
//! local path to Android's package installer. Android always asks the user to authorize
//! "Install unknown apps" and confirm the installation dialog.

#![cfg_attr(not(target_os = "android"), allow(dead_code))]

/// Registers the Android update plugin. A no-op on desktop.
pub(crate) fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    #[cfg(target_os = "android")]
    {
        imp::plugin()
    }
    #[cfg(not(target_os = "android"))]
    {
        tauri::plugin::Builder::new("android-update").build()
    }
}

/// Opens the Android package installer for a verified APK inside the app cache.
///
/// Returns `"installing"` when the system installer was opened, or `"permission_required"`
/// when the user must first allow installs from Party Player.
pub(crate) fn install_apk(path: &str) -> Result<String, String> {
    #[cfg(target_os = "android")]
    {
        imp::install_apk(path)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = path;
        Err("In-app APK installation is only available on Android.".to_owned())
    }
}

#[cfg(target_os = "android")]
mod imp {
    use std::sync::{Mutex, OnceLock};

    use serde_json::{Value, json};
    use tauri::Wry;
    use tauri::plugin::{Builder, PluginHandle, TauriPlugin};

    static HANDLE: OnceLock<Mutex<Option<PluginHandle<Wry>>>> = OnceLock::new();

    fn handle_slot() -> &'static Mutex<Option<PluginHandle<Wry>>> {
        HANDLE.get_or_init(|| Mutex::new(None))
    }

    pub(super) fn plugin() -> TauriPlugin<Wry> {
        Builder::new("android-update")
            .setup(|_app, api| {
                let handle =
                    api.register_android_plugin("app.partyplayer.master", "UpdatePlugin")?;
                let mut guard = handle_slot()
                    .lock()
                    .map_err(|_| std::io::Error::other("android update bridge lock poisoned"))?;
                *guard = Some(handle);
                Ok(())
            })
            .build()
    }

    pub(super) fn install_apk(path: &str) -> Result<String, String> {
        let handle = handle_slot()
            .lock()
            .map_err(|_| "Android update bridge lock is poisoned.".to_owned())?
            .clone()
            .ok_or_else(|| "Android update plugin is not initialized.".to_owned())?;
        let response: Value = handle
            .run_mobile_plugin("installApk", json!({ "path": path }))
            .map_err(|error| format!("Android package installer is unavailable: {error}"))?;
        Ok(response
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("installing")
            .to_owned())
    }
}
