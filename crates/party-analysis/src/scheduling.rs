//! Background scheduling helpers for CPU-intensive analysis work.
//!
//! The orchestration layer (Master) owns the actual worker loop and persistent job queue; this
//! module provides pure priority/power policy helpers plus small cooperative-cancellation and
//! low-priority-thread utilities so every lane applies identical rules.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Nice value applied to background analysis threads on Unix hosts.
pub const BACKGROUND_NICE: i32 = 10;
/// Minimum quiet period between completed background collection analysis jobs.
pub const BACKGROUND_ANALYSIS_COOLDOWN_MS: u64 = 750;
/// Persisted rank for [`AnalysisPriority::BackgroundDiscovery`].
pub const ANALYSIS_PRIORITY_BACKGROUND_RANK: u8 = 0;
/// Persisted rank for [`AnalysisPriority::ManualReanalysis`].
pub const ANALYSIS_PRIORITY_MANUAL_RANK: u8 = 1;
/// Persisted rank for [`AnalysisPriority::ForegroundQueue`].
pub const ANALYSIS_PRIORITY_FOREGROUND_RANK: u8 = 2;

/// Returns the default cooldown between completed background collection analysis jobs.
#[must_use]
pub fn background_analysis_cooldown() -> Duration {
    Duration::from_millis(BACKGROUND_ANALYSIS_COOLDOWN_MS)
}

/// Analysis work priority class, ordered from lowest to highest.
///
/// Persistent queues store [`AnalysisPriority::rank`] as an integer and restore it with
/// [`AnalysisPriority::from_rank`] so priority survives pause/requeue and restarts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisPriority {
    /// Automatic collection discovery analysis (lowest, pausable background work).
    BackgroundDiscovery,
    /// Explicit host-requested reanalysis of library tracks.
    ManualReanalysis,
    /// Current/next queued track analysis (highest, always allowed to run).
    ForegroundQueue,
}

impl AnalysisPriority {
    /// Stable integer rank persisted in job stores (`0` lowest, `2` highest).
    #[must_use]
    pub const fn rank(self) -> u8 {
        match self {
            Self::BackgroundDiscovery => ANALYSIS_PRIORITY_BACKGROUND_RANK,
            Self::ManualReanalysis => ANALYSIS_PRIORITY_MANUAL_RANK,
            Self::ForegroundQueue => ANALYSIS_PRIORITY_FOREGROUND_RANK,
        }
    }

    /// Restores a priority from its persisted integer rank.
    #[must_use]
    pub const fn from_rank(rank: u8) -> Option<Self> {
        match rank {
            ANALYSIS_PRIORITY_BACKGROUND_RANK => Some(Self::BackgroundDiscovery),
            ANALYSIS_PRIORITY_MANUAL_RANK => Some(Self::ManualReanalysis),
            ANALYSIS_PRIORITY_FOREGROUND_RANK => Some(Self::ForegroundQueue),
            _ => None,
        }
    }

    /// Stable snake_case identifier used in logs and persistence adapters.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BackgroundDiscovery => "background_discovery",
            Self::ManualReanalysis => "manual_reanalysis",
            Self::ForegroundQueue => "foreground_queue",
        }
    }

    /// Parses a stable snake_case priority identifier.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "background_discovery" => Some(Self::BackgroundDiscovery),
            "manual_reanalysis" => Some(Self::ManualReanalysis),
            "foreground_queue" => Some(Self::ForegroundQueue),
            _ => None,
        }
    }

    /// Whether this class is foreground queue/current/next work.
    #[must_use]
    pub const fn is_foreground(self) -> bool {
        matches!(self, Self::ForegroundQueue)
    }

    /// Whether this class may be paused on playback/power conditions.
    #[must_use]
    pub const fn is_background(self) -> bool {
        matches!(self, Self::BackgroundDiscovery)
    }
}

/// Best-effort platform power state. Unknown defaults to all `false` (normal operation).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PowerState {
    /// Device is currently running on battery power.
    pub on_battery: bool,
    /// Device is charging (or connected to mains power).
    pub charging: bool,
    /// Platform reports low battery (or battery level below the safe threshold).
    pub low_battery: bool,
    /// Platform power-saver / low-power mode is active.
    pub power_saver: bool,
}

impl PowerState {
    /// Unknown/neutral state treated as normal operation.
    #[must_use]
    pub const fn unknown() -> Self {
        Self {
            on_battery: false,
            charging: false,
            low_battery: false,
            power_saver: false,
        }
    }

    /// Whether the state carries no platform signal.
    #[must_use]
    pub const fn is_unknown(self) -> bool {
        !self.on_battery && !self.charging && !self.low_battery && !self.power_saver
    }

    /// Whether background collection analysis should pause under this power state.
    ///
    /// When the host disabled the pause-on-battery setting (`pause_on_battery == false`) the
    /// policy leaves background work enabled. Otherwise background work pauses on power saver,
    /// low battery, or while unplugged on battery.
    #[must_use]
    pub const fn pauses_background_analysis(self, pause_on_battery: bool) -> bool {
        pause_on_battery
            && (self.power_saver || self.low_battery || (self.on_battery && !self.charging))
    }
}

/// Inputs for the pure background-analysis start/continue policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackgroundAnalysisContext {
    /// Playback is playing, loading/preparing, seeking or transitioning.
    pub playback_active: bool,
    /// Foreground current/next/queued analysis is waiting for the lane.
    pub foreground_pending: bool,
    /// Inter-job cooldown after a completed background job has not elapsed yet.
    pub cooldown_active: bool,
    /// Latest platform power state.
    pub power: PowerState,
    /// Host setting `pause_analysis_on_battery` (default enabled).
    pub pause_on_battery: bool,
}

impl Default for BackgroundAnalysisContext {
    fn default() -> Self {
        Self {
            playback_active: false,
            foreground_pending: false,
            cooldown_active: false,
            power: PowerState::unknown(),
            pause_on_battery: true,
        }
    }
}

/// Why background analysis must not start (or should yield).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundAnalysisPause {
    /// Playback is active (playing, loading, seeking or transitioning).
    PlaybackActive,
    /// Higher-priority foreground queue/current analysis work is waiting.
    ForegroundPending,
    /// Short cooldown between completed background jobs has not elapsed.
    Cooldown,
    /// Battery/power-saver/low-power policy pauses background work.
    Power,
}

/// Result of evaluating the background analysis policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundAnalysisDecision {
    /// Background work may start (or continue).
    Run,
    /// Background work must not start, or should cooperatively yield.
    Pause(BackgroundAnalysisPause),
}

impl BackgroundAnalysisDecision {
    /// Whether background work is allowed.
    #[must_use]
    pub const fn is_run(self) -> bool {
        matches!(self, Self::Run)
    }
}

impl BackgroundAnalysisContext {
    /// Evaluates whether background collection analysis may start or continue.
    #[must_use]
    pub const fn decision(&self) -> BackgroundAnalysisDecision {
        if self.playback_active {
            BackgroundAnalysisDecision::Pause(BackgroundAnalysisPause::PlaybackActive)
        } else if self.foreground_pending {
            BackgroundAnalysisDecision::Pause(BackgroundAnalysisPause::ForegroundPending)
        } else if self.cooldown_active {
            BackgroundAnalysisDecision::Pause(BackgroundAnalysisPause::Cooldown)
        } else if self.power.pauses_background_analysis(self.pause_on_battery) {
            BackgroundAnalysisDecision::Pause(BackgroundAnalysisPause::Power)
        } else {
            BackgroundAnalysisDecision::Run
        }
    }

    /// Convenience boolean form of [`Self::decision`].
    #[must_use]
    pub const fn can_run(&self) -> bool {
        self.decision().is_run()
    }
}

/// Returns whether background analysis is allowed to start under `context`.
#[must_use]
pub const fn can_start_background_analysis(context: &BackgroundAnalysisContext) -> bool {
    context.can_run()
}

/// Returns whether an in-flight background job must cooperatively cancel/requeue immediately.
///
/// Unlike start gating this ignores the inter-job cooldown (which only delays the next job) and
/// reacts to playback, waiting foreground work or a power-policy pause.
#[must_use]
pub const fn should_cancel_background_analysis(
    playback_active: bool,
    foreground_pending: bool,
    power: PowerState,
    pause_on_battery: bool,
) -> bool {
    playback_active || foreground_pending || power.pauses_background_analysis(pause_on_battery)
}

/// Cooperative cancellation check returning the canonical error message when cancelled.
pub fn check_cancel(cancel: Option<&AtomicBool>) -> Result<(), &'static str> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        Err(crate::ANALYSIS_CANCELLED_ERROR)
    } else {
        Ok(())
    }
}

/// Cooperative yield point for chunked loops; returns cancellation error when flagged and yields
/// the CPU slice otherwise so background analysis never monopolizes a core.
pub fn cooperative_yield(cancel: Option<&AtomicBool>) -> Result<(), &'static str> {
    check_cancel(cancel)?;
    std::thread::yield_now();
    Ok(())
}

/// Best-effort lowering of the calling thread's CPU scheduling priority.
///
/// Linux/Android identify tasks by thread ID for `PRIO_PROCESS`, so this only affects the
/// current analysis worker or Rayon inference thread and never lowers the audio, UI or main
/// process priority. Returns `true` when the priority was lowered (or was already lowered);
/// other platforms are a no-op returning `false`.
pub fn lower_current_thread_priority() -> bool {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let tid = rustix::thread::gettid();
        match rustix::process::getpriority_process(Some(tid)) {
            Ok(current) if current >= BACKGROUND_NICE => true,
            _ => rustix::process::setpriority_process(Some(tid), BACKGROUND_NICE).is_ok(),
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        false
    }
}

/// Spawns a named OS thread whose thread-local priority is lowered before running `task`.
///
/// This is a low-level helper for lane workers; it creates one thread per call and does not
/// manage a pool or a background queue.
pub fn spawn_low_priority<F, T>(name: &str, task: F) -> std::io::Result<std::thread::JoinHandle<T>>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _ = lower_current_thread_priority();
            task()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn lowers_current_thread_priority_without_affecting_the_process() {
        let parent_tid = rustix::thread::gettid();
        let parent_before =
            rustix::process::getpriority_process(Some(parent_tid)).expect("read parent priority");
        let (before, after, lowered) = std::thread::spawn(|| {
            let tid = rustix::thread::gettid();
            let before =
                rustix::process::getpriority_process(Some(tid)).expect("read thread priority");
            let lowered = lower_current_thread_priority();
            let after =
                rustix::process::getpriority_process(Some(tid)).expect("read lowered priority");
            (before, after, lowered)
        })
        .join()
        .expect("priority test thread");
        assert!(lowered, "lowering a fresh thread priority should succeed");
        assert!(after >= before);
        assert!(after >= BACKGROUND_NICE);
        let parent_after = rustix::process::getpriority_process(Some(parent_tid))
            .expect("read parent priority after");
        assert_eq!(parent_after, parent_before);
    }

    #[test]
    fn priority_rank_roundtrips_and_orders_foreground_highest() {
        let priorities = [
            AnalysisPriority::BackgroundDiscovery,
            AnalysisPriority::ManualReanalysis,
            AnalysisPriority::ForegroundQueue,
        ];
        for priority in priorities {
            assert_eq!(AnalysisPriority::from_rank(priority.rank()), Some(priority));
            assert_eq!(AnalysisPriority::parse(priority.as_str()), Some(priority));
        }
        assert!(AnalysisPriority::ForegroundQueue > AnalysisPriority::ManualReanalysis);
        assert!(AnalysisPriority::ManualReanalysis > AnalysisPriority::BackgroundDiscovery);
        assert!(AnalysisPriority::ForegroundQueue.is_foreground());
        assert!(AnalysisPriority::BackgroundDiscovery.is_background());
        assert_eq!(AnalysisPriority::from_rank(9), None);
        assert_eq!(
            serde_json::to_string(&AnalysisPriority::ForegroundQueue).expect("serialize"),
            "\"foreground_queue\""
        );
    }

    #[test]
    fn background_policy_pauses_for_playback_foreground_cooldown_and_power() {
        let run = BackgroundAnalysisContext::default();
        assert_eq!(run.decision(), BackgroundAnalysisDecision::Run);

        let mut context = BackgroundAnalysisContext {
            playback_active: true,
            foreground_pending: true,
            cooldown_active: true,
            ..BackgroundAnalysisContext::default()
        };
        assert_eq!(
            context.decision(),
            BackgroundAnalysisDecision::Pause(BackgroundAnalysisPause::PlaybackActive)
        );
        assert!(should_cancel_background_analysis(
            true,
            false,
            PowerState::unknown(),
            true
        ));

        context.playback_active = false;
        assert_eq!(
            context.decision(),
            BackgroundAnalysisDecision::Pause(BackgroundAnalysisPause::ForegroundPending)
        );

        context.foreground_pending = false;
        assert_eq!(
            context.decision(),
            BackgroundAnalysisDecision::Pause(BackgroundAnalysisPause::Cooldown)
        );

        context.cooldown_active = false;
        assert!(context.can_run());
    }

    #[test]
    fn power_policy_matrix_respects_host_toggle_and_unknown_defaults() {
        let unknown = PowerState::unknown();
        assert!(unknown.is_unknown());
        assert!(!unknown.pauses_background_analysis(true));

        let on_battery = PowerState {
            on_battery: true,
            ..PowerState::unknown()
        };
        assert!(on_battery.pauses_background_analysis(true));
        assert!(!on_battery.pauses_background_analysis(false));

        let charging = PowerState {
            on_battery: false,
            charging: true,
            ..PowerState::unknown()
        };
        assert!(!charging.pauses_background_analysis(true));

        let plugged_but_on_battery_flag = PowerState {
            on_battery: true,
            charging: true,
            ..PowerState::unknown()
        };
        assert!(!plugged_but_on_battery_flag.pauses_background_analysis(true));

        for state in [
            PowerState {
                low_battery: true,
                ..PowerState::unknown()
            },
            PowerState {
                power_saver: true,
                ..PowerState::unknown()
            },
        ] {
            assert!(state.pauses_background_analysis(true));
            assert!(!state.pauses_background_analysis(false));
            let context = BackgroundAnalysisContext {
                power: state,
                pause_on_battery: true,
                ..BackgroundAnalysisContext::default()
            };
            assert_eq!(
                context.decision(),
                BackgroundAnalysisDecision::Pause(BackgroundAnalysisPause::Power)
            );
            assert!(should_cancel_background_analysis(false, false, state, true));
        }

        let legacy: PowerState = serde_json::from_str("{}").expect("deserialize defaults");
        assert_eq!(legacy, PowerState::unknown());
    }

    #[test]
    fn cancellation_and_spawn_helpers_are_cooperative() {
        let flag = AtomicBool::new(false);
        assert!(check_cancel(Some(&flag)).is_ok());
        assert!(check_cancel(None).is_ok());
        assert!(cooperative_yield(Some(&flag)).is_ok());
        flag.store(true, Ordering::SeqCst);
        assert_eq!(
            check_cancel(Some(&flag)),
            Err(crate::ANALYSIS_CANCELLED_ERROR)
        );
        assert_eq!(
            cooperative_yield(Some(&flag)),
            Err(crate::ANALYSIS_CANCELLED_ERROR)
        );

        let handle = spawn_low_priority("party-analysis-test", || 42_u32).expect("spawn");
        assert_eq!(handle.join().expect("join"), 42);
    }
}
