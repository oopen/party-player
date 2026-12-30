//! Best-effort platform power state for background analysis pausing (spec 022 FR-016).
//!
//! Unknown state is always treated as normal (never pauses analysis). Android uses the
//! `PowerManager`/`BatteryManager` bridge in `android_power.rs`; Linux reads
//! `/sys/class/power_supply`; other desktops report unknown.

#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

pub const LOW_BATTERY_THRESHOLD: u8 = 20;
const REFRESH_TTL: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PowerState {
    /// Whether platform data was available; unknown defaults behave as normal power.
    pub available: bool,
    pub on_battery: bool,
    pub charging: bool,
    pub low_battery: bool,
    pub power_saver: bool,
    pub battery_percent: Option<u8>,
}

impl PowerState {
    pub fn unknown() -> Self {
        Self::default()
    }

    /// True when background analysis should pause under the battery policy.
    pub fn is_constrained(&self) -> bool {
        if !self.available {
            return false;
        }
        self.power_saver || self.low_battery || (self.on_battery && !self.charging)
    }
}

/// Pure policy: pause background collection analysis only when the host setting is enabled and
/// the platform reports a constrained power state. Foreground queue analysis is never paused.
pub fn should_pause_background_analysis(
    power: &PowerState,
    pause_analysis_on_battery: bool,
) -> bool {
    pause_analysis_on_battery && power.is_constrained()
}

pub struct PowerMonitor {
    state: Mutex<PowerState>,
    last_refresh: Mutex<Option<Instant>>,
}

impl Default for PowerMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl PowerMonitor {
    pub fn new() -> Self {
        let state = read_platform_power_state();
        Self {
            state: Mutex::new(state),
            last_refresh: Mutex::new(Some(Instant::now())),
        }
    }

    #[allow(dead_code)]
    pub fn current(&self) -> PowerState {
        self.state
            .lock()
            .map(|state| state.clone())
            .unwrap_or_default()
    }

    pub fn refresh(&self) -> PowerState {
        let next = read_platform_power_state();
        if let Ok(mut state) = self.state.lock() {
            *state = next.clone();
        }
        if let Ok(mut last) = self.last_refresh.lock() {
            *last = Some(Instant::now());
        }
        next
    }

    pub fn refresh_if_due(&self) -> PowerState {
        let due = self
            .last_refresh
            .lock()
            .map(|last| last.is_none_or(|at| at.elapsed() >= REFRESH_TTL))
            .unwrap_or(true);
        if due { self.refresh() } else { self.current() }
    }
}

#[cfg(target_os = "android")]
pub fn read_platform_power_state() -> PowerState {
    crate::android_power::query_state()
}

#[cfg(target_os = "linux")]
pub fn read_platform_power_state() -> PowerState {
    read_linux_power_state(Path::new("/sys/class/power_supply"))
}

#[cfg(all(not(target_os = "linux"), not(target_os = "android")))]
pub fn read_platform_power_state() -> PowerState {
    PowerState::unknown()
}

#[cfg(target_os = "linux")]
pub(crate) fn read_linux_power_state(sysfs_root: &Path) -> PowerState {
    let Ok(entries) = fs::read_dir(sysfs_root) else {
        return PowerState::unknown();
    };
    let mut battery_present = false;
    let mut mains_online = false;
    let mut any_charging = false;
    let mut battery_percent: Option<u8> = None;
    let mut battery_capacity_sum = 0u32;
    let mut battery_capacity_count = 0u32;
    for entry in entries.flatten() {
        let path = entry.path();
        let supply_type = read_trimmed(&path.join("type")).unwrap_or_default();
        if supply_type.eq_ignore_ascii_case("Battery") {
            let present = read_trimmed(&path.join("present"))
                .map(|value| value == "1")
                .unwrap_or(true);
            if !present {
                continue;
            }
            let capacity = read_trimmed(&path.join("capacity"))
                .and_then(|value| value.parse::<u8>().ok())
                .filter(|value| *value <= 100);
            if let Some(capacity) = capacity {
                battery_capacity_sum = battery_capacity_sum.saturating_add(u32::from(capacity));
                battery_capacity_count += 1;
            }
            let status = read_trimmed(&path.join("status")).unwrap_or_default();
            let status_lower = status.to_ascii_lowercase();
            if status_lower == "charging" || status_lower == "full" {
                any_charging = true;
            }
            battery_present = true;
        } else if (supply_type.eq_ignore_ascii_case("Mains")
            || supply_type.eq_ignore_ascii_case("USB"))
            && read_trimmed(&path.join("online")).is_some_and(|value| value == "1")
        {
            mains_online = true;
        }
    }
    if !battery_present {
        return PowerState::unknown();
    }
    if let Some(average) =
        (battery_capacity_sum + battery_capacity_count / 2).checked_div(battery_capacity_count)
    {
        battery_percent = Some(average.min(100) as u8);
    }
    let charging = mains_online || any_charging;
    let on_battery = !mains_online && !any_charging;
    let low_battery =
        on_battery && battery_percent.is_some_and(|percent| percent <= LOW_BATTERY_THRESHOLD);
    let power_saver = read_platform_profile().is_some_and(|profile| {
        let profile = profile.to_ascii_lowercase();
        profile.contains("low-power")
            || profile.contains("powersave")
            || profile.contains("power-saver")
    });
    PowerState {
        available: true,
        on_battery,
        charging,
        low_battery,
        power_saver,
        battery_percent,
    }
}

#[cfg(target_os = "linux")]
fn read_platform_profile() -> Option<String> {
    read_trimmed(Path::new("/sys/firmware/acpi/platform_profile"))
}

#[cfg(target_os = "linux")]
fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_policy_matrix() {
        let normal = PowerState {
            available: true,
            charging: true,
            ..PowerState::default()
        };
        assert!(!should_pause_background_analysis(&normal, true));
        assert!(!normal.is_constrained());

        let battery = PowerState {
            available: true,
            on_battery: true,
            battery_percent: Some(80),
            ..PowerState::default()
        };
        assert!(battery.is_constrained());
        assert!(should_pause_background_analysis(&battery, true));
        assert!(!should_pause_background_analysis(&battery, false));

        let low = PowerState {
            available: true,
            on_battery: true,
            low_battery: true,
            battery_percent: Some(12),
            ..PowerState::default()
        };
        assert!(low.is_constrained());

        let saver = PowerState {
            available: true,
            charging: true,
            power_saver: true,
            ..PowerState::default()
        };
        assert!(saver.is_constrained());

        let unknown = PowerState::unknown();
        assert!(!unknown.is_constrained());
        assert!(!should_pause_background_analysis(&unknown, true));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_sysfs_reads_battery_capacity_and_mains_state() {
        let root = std::env::temp_dir().join(format!("party-power-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let battery = root.join("BAT0");
        let ac = root.join("AC0");
        fs::create_dir_all(&battery).expect("battery dir");
        fs::create_dir_all(&ac).expect("ac dir");
        fs::write(battery.join("type"), "Battery\n").expect("type");
        fs::write(battery.join("present"), "1\n").expect("present");
        fs::write(battery.join("capacity"), "15\n").expect("capacity");
        fs::write(battery.join("status"), "Discharging\n").expect("status");
        fs::write(ac.join("type"), "Mains\n").expect("ac type");
        fs::write(ac.join("online"), "0\n").expect("online");
        let state = read_linux_power_state(&root);
        assert!(state.available);
        assert!(state.on_battery);
        assert!(state.low_battery);
        assert_eq!(state.battery_percent, Some(15));
        fs::write(ac.join("online"), "1\n").expect("online");
        fs::write(battery.join("status"), "Charging\n").expect("status");
        let plugged = read_linux_power_state(&root);
        assert!(!plugged.on_battery);
        assert!(plugged.charging);
        assert!(!plugged.low_battery);
        let _ = fs::remove_dir_all(&root);
    }
}
