//! Android PowerManager/BatteryManager polling bridge for spec 022 FR-016.
//!
//! On Android this module registers `PowerPlugin` and polls `getState` from the monitor loop
//! (never on the UI thread). Other targets are safe no-ops returning unknown power state.

#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use crate::power::PowerState;

pub(crate) fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    #[cfg(target_os = "android")]
    {
        imp::plugin()
    }
    #[cfg(not(target_os = "android"))]
    {
        tauri::plugin::Builder::new("android-power").build()
    }
}

pub(crate) fn query_state() -> PowerState {
    #[cfg(target_os = "android")]
    {
        imp::query_state()
    }
    #[cfg(not(target_os = "android"))]
    {
        PowerState::unknown()
    }
}

#[cfg(target_os = "android")]
mod imp {
    use std::sync::{Mutex, OnceLock};

    use serde_json::{Value, json};
    use tauri::Wry;
    use tauri::plugin::{Builder, PluginHandle, TauriPlugin};

    use crate::power::PowerState;

    static HANDLE: OnceLock<Mutex<Option<PluginHandle<Wry>>>> = OnceLock::new();

    fn handle_slot() -> &'static Mutex<Option<PluginHandle<Wry>>> {
        HANDLE.get_or_init(|| Mutex::new(None))
    }

    pub(super) fn plugin() -> TauriPlugin<Wry> {
        Builder::new("android-power")
            .setup(|_app, api| {
                let handle =
                    api.register_android_plugin("app.partyplayer.master", "PowerPlugin")?;
                let mut guard = handle_slot()
                    .lock()
                    .map_err(|_| std::io::Error::other("android power bridge lock poisoned"))?;
                *guard = Some(handle);
                Ok(())
            })
            .build()
    }

    pub(super) fn query_state() -> PowerState {
        let Some(handle) = handle_slot()
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().cloned())
        else {
            return PowerState::unknown();
        };
        let Ok(value) = handle.run_mobile_plugin::<Value>("getState", json!({})) else {
            return PowerState::unknown();
        };
        let available = value
            .get("available")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !available {
            return PowerState::unknown();
        }
        let on_battery = value
            .get("onBattery")
            .or_else(|| value.get("on_battery"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let charging = value
            .get("charging")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let low_battery = value
            .get("lowBattery")
            .or_else(|| value.get("low_battery"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let power_saver = value
            .get("powerSaver")
            .or_else(|| value.get("power_saver"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let battery_percent = value
            .get("batteryPercent")
            .or_else(|| value.get("battery_percent"))
            .and_then(Value::as_u64)
            .and_then(|percent| u8::try_from(percent.min(100)).ok());
        PowerState {
            available: true,
            on_battery,
            charging,
            low_battery,
            power_saver,
            battery_percent,
        }
    }
}
