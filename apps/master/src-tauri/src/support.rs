//! Pure support-reminder policy and funding-channel presence helpers (spec 025).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub(crate) const DAY_SECS: u64 = 24 * 60 * 60;
pub(crate) const FIRST_USE_DELAY_SECS: u64 = 7 * DAY_SECS;
pub(crate) const MIN_INTERVAL_SECS: u64 = 72 * 60 * 60;
pub(crate) const MAX_INTERVAL_SECS: u64 = 168 * 60 * 60;
pub(crate) const ROLLING_WINDOW_SECS: u64 = 30 * DAY_SECS;
pub(crate) const MAX_IMPRESSIONS_PER_WINDOW: usize = 3;
pub(crate) const DEFAULT_SNOOZE_DAYS: u32 = 14;
pub(crate) const MAX_SNOOZE_DAYS: u32 = 365;

const FUNDING_CONFIG_JSON: &str = include_str!("../../src/lib/funding/config.json");

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SupportPromptSettings {
    #[serde(default)]
    pub(crate) opt_out: bool,
    #[serde(default)]
    pub(crate) snoozed_until_unix: Option<u64>,
    #[serde(default)]
    pub(crate) next_eligible_unix: Option<u64>,
    #[serde(default)]
    pub(crate) recent_impressions_unix: Vec<u64>,
    #[serde(default)]
    pub(crate) first_seen_unix: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SupportPromptStateDto {
    pub(crate) eligible: bool,
    pub(crate) opt_out: bool,
    pub(crate) snoozed_until_unix: Option<u64>,
    pub(crate) next_eligible_unix: Option<u64>,
    pub(crate) blocked_reason: Option<String>,
    pub(crate) configured_channel_present: bool,
}

pub(crate) struct SupportPromptInputs<'a> {
    pub(crate) now_unix: u64,
    pub(crate) rng_unit: f64,
    pub(crate) settings: &'a SupportPromptSettings,
    pub(crate) has_configured_channel: bool,
    pub(crate) playback_active: bool,
    pub(crate) party_running: bool,
}

fn sanitize_rng_unit(rng_unit: f64) -> f64 {
    if rng_unit.is_finite() {
        rng_unit.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Maps an injected RNG output in `[0, 1]` to a randomized 72–168 hour interval.
pub(crate) fn random_interval_secs(rng_unit: f64) -> u64 {
    let span = MAX_INTERVAL_SECS - MIN_INTERVAL_SECS;
    let offset = (sanitize_rng_unit(rng_unit) * span as f64).floor() as u64;
    MIN_INTERVAL_SECS.saturating_add(offset.min(span))
}

pub(crate) fn random_unit_from_seed(seed: u64) -> f64 {
    let mut value = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^= value >> 31;
    ((value >> 11) as f64) / ((1u64 << 53) as f64)
}

pub(crate) fn random_unit() -> f64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos() as u64);
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let seed =
        nanos ^ counter.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (u64::from(std::process::id()) << 32);
    random_unit_from_seed(seed)
}

pub(crate) fn prune_impressions(settings: &mut SupportPromptSettings, now_unix: u64) {
    let window_start = now_unix.saturating_sub(ROLLING_WINDOW_SECS);
    settings
        .recent_impressions_unix
        .retain(|&timestamp| timestamp >= window_start);
    settings.recent_impressions_unix.sort_unstable();
}

pub(crate) fn record_impression(
    settings: &mut SupportPromptSettings,
    now_unix: u64,
    rng_unit: f64,
) {
    if settings.first_seen_unix.is_none() {
        settings.first_seen_unix = Some(now_unix);
    }
    settings.recent_impressions_unix.push(now_unix);
    prune_impressions(settings, now_unix);
    settings.next_eligible_unix = Some(now_unix.saturating_add(random_interval_secs(rng_unit)));
}

pub(crate) fn snooze_prompt(
    settings: &mut SupportPromptSettings,
    now_unix: u64,
    days: u32,
) -> Result<(), String> {
    if days == 0 || days > MAX_SNOOZE_DAYS {
        return Err(format!(
            "Snooze days must be between 1 and {MAX_SNOOZE_DAYS}."
        ));
    }
    if settings.first_seen_unix.is_none() {
        settings.first_seen_unix = Some(now_unix);
    }
    let snooze_secs = u64::from(days).saturating_mul(DAY_SECS);
    settings.snoozed_until_unix = Some(now_unix.saturating_add(snooze_secs));
    Ok(())
}

pub(crate) fn set_opt_out(settings: &mut SupportPromptSettings, opt_out: bool, now_unix: u64) {
    if settings.first_seen_unix.is_none() {
        settings.first_seen_unix = Some(now_unix);
    }
    settings.opt_out = opt_out;
    if opt_out {
        settings.snoozed_until_unix = None;
    }
}

fn recent_impressions(settings: &SupportPromptSettings, now_unix: u64) -> Vec<u64> {
    let window_start = now_unix.saturating_sub(ROLLING_WINDOW_SECS);
    let mut recent: Vec<u64> = settings
        .recent_impressions_unix
        .iter()
        .copied()
        .filter(|&timestamp| timestamp >= window_start)
        .collect();
    recent.sort_unstable();
    recent
}

fn effective_next_eligible(
    settings: &SupportPromptSettings,
    recent: &[u64],
    now_unix: u64,
    rng_unit: f64,
) -> u64 {
    let first_seen = settings.first_seen_unix.unwrap_or(now_unix);
    let first_eligible = first_seen.saturating_add(FIRST_USE_DELAY_SECS);
    match recent.last().copied() {
        Some(last) => {
            let min_next = last.saturating_add(MIN_INTERVAL_SECS);
            let scheduled = settings
                .next_eligible_unix
                .unwrap_or_else(|| last.saturating_add(random_interval_secs(rng_unit)));
            scheduled.max(min_next)
        }
        None => settings
            .next_eligible_unix
            .unwrap_or(first_eligible)
            .max(first_eligible),
    }
}

pub(crate) fn evaluate_support_prompt(inputs: &SupportPromptInputs<'_>) -> SupportPromptStateDto {
    let settings = inputs.settings;
    let now = inputs.now_unix;
    let recent = recent_impressions(settings, now);
    let first_seen = settings.first_seen_unix.unwrap_or(now);
    let first_eligible = first_seen.saturating_add(FIRST_USE_DELAY_SECS);
    let schedule_next =
        effective_next_eligible(settings, &recent, now, inputs.rng_unit).max(first_eligible);
    let cap_release = if recent.len() >= MAX_IMPRESSIONS_PER_WINDOW {
        let release_index = recent.len() - MAX_IMPRESSIONS_PER_WINDOW;
        Some(
            recent[release_index]
                .saturating_add(ROLLING_WINDOW_SECS)
                .saturating_add(1),
        )
    } else {
        None
    };
    let next_after_blocks = cap_release.map_or(schedule_next, |release| schedule_next.max(release));
    let state =
        |eligible: bool, blocked_reason: Option<&str>, next: Option<u64>| SupportPromptStateDto {
            eligible,
            opt_out: settings.opt_out,
            snoozed_until_unix: settings.snoozed_until_unix,
            next_eligible_unix: next,
            blocked_reason: blocked_reason.map(str::to_owned),
            configured_channel_present: inputs.has_configured_channel,
        };

    if settings.opt_out {
        return state(false, Some("opted_out"), None);
    }
    if !inputs.has_configured_channel {
        return state(false, Some("no_configured_channel"), None);
    }
    if let Some(snoozed_until) = settings.snoozed_until_unix
        && snoozed_until > now
    {
        return state(
            false,
            Some("snoozed"),
            Some(next_after_blocks.max(snoozed_until)),
        );
    }
    if inputs.playback_active {
        return state(false, Some("playback_active"), Some(next_after_blocks));
    }
    if inputs.party_running {
        return state(false, Some("party_running"), Some(next_after_blocks));
    }
    if now < first_eligible {
        return state(false, Some("first_use_grace"), Some(next_after_blocks));
    }
    if cap_release.is_some() {
        return state(false, Some("rolling_cap"), Some(next_after_blocks));
    }
    if now < schedule_next {
        return state(false, Some("scheduled"), Some(next_after_blocks));
    }
    state(true, None, Some(schedule_next))
}

fn placeholder_segment(segment: &str) -> bool {
    matches!(
        segment.to_ascii_lowercase().as_str(),
        "tbd"
            | "todo"
            | "fixme"
            | "replace_me"
            | "replace-me"
            | "placeholder"
            | "username"
            | "your-username"
            | "your_username"
            | "yourname"
            | "handle"
    )
}

fn valid_channel_url(channel_id: &str, url: &str) -> bool {
    if url.is_empty()
        || url != url.trim()
        || url.len() > 2048
        || url
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
        || url.contains('\\')
    {
        return false;
    }
    let lower_url = url.to_ascii_lowercase();
    let Some(rest) = lower_url.strip_prefix("https://") else {
        return false;
    };
    let Some((authority, path)) = rest.split_once('/') else {
        return false;
    };
    if authority.is_empty() || authority.contains('@') || authority.contains(':') || path.is_empty()
    {
        return false;
    }
    let host = authority;
    let normalized_path = format!("/{}", path.trim_end_matches('/'));
    let (expected_host, relative) = match channel_id {
        "github_sponsors" => ("github.com", normalized_path.strip_prefix("/sponsors/")),
        "ko_fi" => ("ko-fi.com", normalized_path.strip_prefix('/')),
        "liberapay" => ("liberapay.com", normalized_path.strip_prefix('/')),
        "open_collective" => ("opencollective.com", normalized_path.strip_prefix('/')),
        "buy_me_a_coffee" => ("buymeacoffee.com", normalized_path.strip_prefix('/')),
        _ => return false,
    };
    if host != expected_host {
        return false;
    }
    let Some(segment) = relative else {
        return false;
    };
    if segment.is_empty()
        || segment.contains('/')
        || segment.contains('?')
        || segment.contains('#')
        || segment.contains('@')
        || placeholder_segment(segment)
        || segment.ends_with('.')
    {
        return false;
    }
    let mut characters = segment.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && segment.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
}

pub(crate) fn configured_channel_present_from_json(json: &str) -> bool {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(json) else {
        return false;
    };
    let Some(channels) = root.get("channels").and_then(|value| value.as_array()) else {
        return false;
    };
    channels.iter().any(|channel| {
        let Some(id) = channel.get("id").and_then(|value| value.as_str()) else {
            return false;
        };
        let enabled = channel
            .get("enabled")
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        let url = channel
            .get("url")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        enabled && valid_channel_url(id, url)
    })
}

pub(crate) fn configured_channel_present() -> bool {
    configured_channel_present_from_json(FUNDING_CONFIG_JSON)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn due_settings() -> SupportPromptSettings {
        SupportPromptSettings {
            first_seen_unix: Some(0),
            ..SupportPromptSettings::default()
        }
    }

    fn evaluate(settings: &SupportPromptSettings, now: u64, rng: f64) -> SupportPromptStateDto {
        evaluate_support_prompt(&SupportPromptInputs {
            now_unix: now,
            rng_unit: rng,
            settings,
            has_configured_channel: true,
            playback_active: false,
            party_running: false,
        })
    }

    #[test]
    fn defaults_and_first_use_grace_require_seven_days() {
        let default_settings = SupportPromptSettings::default();
        assert!(!default_settings.opt_out);
        assert_eq!(default_settings.snoozed_until_unix, None);
        assert_eq!(default_settings.next_eligible_unix, None);
        assert!(default_settings.recent_impressions_unix.is_empty());
        assert_eq!(default_settings.first_seen_unix, None);

        let default_state = evaluate(&default_settings, 1_000, 0.5);
        assert!(!default_state.eligible);
        assert_eq!(
            default_state.blocked_reason.as_deref(),
            Some("first_use_grace")
        );
        assert_eq!(
            default_state.next_eligible_unix,
            Some(1_000 + FIRST_USE_DELAY_SECS)
        );
        assert!(default_state.configured_channel_present);

        let settings = due_settings();
        let early = evaluate(&settings, FIRST_USE_DELAY_SECS - 1, 0.5);
        assert!(!early.eligible);
        assert_eq!(early.blocked_reason.as_deref(), Some("first_use_grace"));
        assert_eq!(early.next_eligible_unix, Some(FIRST_USE_DELAY_SECS));

        let eligible = evaluate(&settings, FIRST_USE_DELAY_SECS, 0.5);
        assert!(eligible.eligible);
        assert_eq!(eligible.blocked_reason, None);
        assert_eq!(eligible.next_eligible_unix, Some(FIRST_USE_DELAY_SECS));
    }

    #[test]
    fn no_channel_opt_out_and_snooze_block_eligibility() {
        let settings = due_settings();
        let no_channel = evaluate_support_prompt(&SupportPromptInputs {
            now_unix: FIRST_USE_DELAY_SECS,
            rng_unit: 0.5,
            settings: &settings,
            has_configured_channel: false,
            playback_active: false,
            party_running: false,
        });
        assert!(!no_channel.eligible);
        assert_eq!(
            no_channel.blocked_reason.as_deref(),
            Some("no_configured_channel")
        );
        assert_eq!(no_channel.next_eligible_unix, None);
        assert!(!no_channel.configured_channel_present);

        let mut snoozed = due_settings();
        assert!(snooze_prompt(&mut snoozed, 100, 0).is_err());
        assert!(snooze_prompt(&mut snoozed, 100, MAX_SNOOZE_DAYS + 1).is_err());
        snooze_prompt(&mut snoozed, 100, 14).expect("snooze");
        let snoozed_until = snoozed.snoozed_until_unix.expect("snoozed until");
        assert_eq!(snoozed_until, 100 + 14 * DAY_SECS);
        let blocked = evaluate(&snoozed, snoozed_until - 1, 0.5);
        assert!(!blocked.eligible);
        assert_eq!(blocked.blocked_reason.as_deref(), Some("snoozed"));
        assert!(blocked.next_eligible_unix.expect("next") >= snoozed_until);
        assert!(evaluate(&snoozed, snoozed_until, 0.5).eligible);

        let mut opted_out = due_settings();
        set_opt_out(&mut opted_out, true, 0);
        let blocked = evaluate(&opted_out, FIRST_USE_DELAY_SECS * 100, 0.5);
        assert!(!blocked.eligible);
        assert_eq!(blocked.blocked_reason.as_deref(), Some("opted_out"));
        assert_eq!(blocked.next_eligible_unix, None);
        assert!(blocked.opt_out);
        set_opt_out(&mut opted_out, false, 0);
        assert!(evaluate(&opted_out, FIRST_USE_DELAY_SECS, 0.5).eligible);
    }

    #[test]
    fn randomized_interval_bounds_and_minimum_gap_are_enforced() {
        assert_eq!(random_interval_secs(0.0), MIN_INTERVAL_SECS);
        assert_eq!(
            random_interval_secs(0.5),
            MIN_INTERVAL_SECS + (MAX_INTERVAL_SECS - MIN_INTERVAL_SECS) / 2
        );
        assert_eq!(random_interval_secs(1.0), MAX_INTERVAL_SECS);
        assert_eq!(random_interval_secs(f64::NAN), MIN_INTERVAL_SECS);
        assert_eq!(random_interval_secs(-1.0), MIN_INTERVAL_SECS);
        assert_eq!(random_interval_secs(2.0), MAX_INTERVAL_SECS);
        assert!((0.0..1.0).contains(&random_unit_from_seed(42)));

        let mut settings = due_settings();
        let now = FIRST_USE_DELAY_SECS;
        record_impression(&mut settings, now, 0.0);
        assert_eq!(settings.recent_impressions_unix, vec![now]);
        assert_eq!(settings.next_eligible_unix, Some(now + MIN_INTERVAL_SECS));
        assert!(!evaluate(&settings, now, 0.5).eligible);
        let before_gap = evaluate(&settings, now + MIN_INTERVAL_SECS - 1, 0.5);
        assert_eq!(before_gap.blocked_reason.as_deref(), Some("scheduled"));
        let at_gap = evaluate(&settings, now + MIN_INTERVAL_SECS, 0.99);
        assert!(
            at_gap.eligible,
            "stored schedule must not be re-rolled with a new rng: {:?}",
            at_gap.blocked_reason
        );

        let mut max_settings = due_settings();
        record_impression(&mut max_settings, now, 1.0);
        assert_eq!(
            max_settings.next_eligible_unix,
            Some(now + MAX_INTERVAL_SECS)
        );

        let mut early_schedule = due_settings();
        early_schedule.recent_impressions_unix = vec![now];
        early_schedule.next_eligible_unix = Some(now + 3_600);
        let early = evaluate(&early_schedule, now + 3_600, 0.0);
        assert!(!early.eligible);
        assert_eq!(early.blocked_reason.as_deref(), Some("scheduled"));
        assert!(early.next_eligible_unix.expect("next") >= now + MIN_INTERVAL_SECS);
        assert!(evaluate(&early_schedule, now + MIN_INTERVAL_SECS, 0.0).eligible);
    }

    #[test]
    fn rolling_cap_three_per_thirty_days_and_pruning_work() {
        let now = 40 * DAY_SECS;
        let oldest = now - 10 * DAY_SECS;
        let settings = SupportPromptSettings {
            first_seen_unix: Some(0),
            recent_impressions_unix: vec![oldest, now - 5 * DAY_SECS, now - DAY_SECS],
            next_eligible_unix: Some(now - DAY_SECS + MIN_INTERVAL_SECS),
            ..SupportPromptSettings::default()
        };
        let capped = evaluate(&settings, now, 0.5);
        assert!(!capped.eligible);
        assert_eq!(capped.blocked_reason.as_deref(), Some("rolling_cap"));
        let released_at = oldest + ROLLING_WINDOW_SECS + 1;
        assert_eq!(capped.next_eligible_unix, Some(released_at));
        let released = evaluate(&settings, released_at, 0.5);
        assert!(
            released.eligible,
            "oldest impression should leave the rolling window: {:?}",
            released.blocked_reason
        );

        let mut pruned = SupportPromptSettings {
            first_seen_unix: Some(0),
            recent_impressions_unix: vec![now - 31 * DAY_SECS, now - ROLLING_WINDOW_SECS],
            ..SupportPromptSettings::default()
        };
        prune_impressions(&mut pruned, now);
        assert_eq!(
            pruned.recent_impressions_unix,
            vec![now - ROLLING_WINDOW_SECS]
        );
        record_impression(&mut pruned, now, 0.0);
        assert_eq!(
            pruned.recent_impressions_unix,
            vec![now - ROLLING_WINDOW_SECS, now]
        );
    }

    #[test]
    fn playback_and_party_suppress_prompt_even_when_due() {
        let settings = due_settings();
        let now = FIRST_USE_DELAY_SECS;
        for (playback_active, party_running, expected_reason) in [
            (true, false, "playback_active"),
            (false, true, "party_running"),
            (true, true, "playback_active"),
        ] {
            let state = evaluate_support_prompt(&SupportPromptInputs {
                now_unix: now,
                rng_unit: 0.5,
                settings: &settings,
                has_configured_channel: true,
                playback_active,
                party_running,
            });
            assert!(!state.eligible);
            assert_eq!(state.blocked_reason.as_deref(), Some(expected_reason));
        }
    }

    #[test]
    fn configured_channel_presence_parses_config_conservatively() {
        assert!(!configured_channel_present_from_json("{not json"));
        assert!(!configured_channel_present_from_json(
            r#"{"schema_version":1,"channels":[]}"#
        ));
        assert!(!configured_channel_present_from_json(
            r#"{"schema_version":1,"channels":[{"id":"github_sponsors","enabled":false,"username":null,"url":null}]}"#
        ));
        assert!(configured_channel_present_from_json(
            r#"{"schema_version":1,"channels":[{"id":"github_sponsors","enabled":true,"username":"fixtureuser","url":"https://github.com/sponsors/fixtureuser"}]}"#
        ));
        assert!(configured_channel_present_from_json(
            r#"{"channels":[{"id":"ko_fi","enabled":true,"url":"https://ko-fi.com/fixtureuser"}]}"#
        ));
        assert!(configured_channel_present_from_json(
            r#"{"channels":[{"id":"liberapay","enabled":true,"url":"https://liberapay.com/fixtureuser"}]}"#
        ));
        assert!(configured_channel_present_from_json(
            r#"{"channels":[{"id":"open_collective","enabled":true,"url":"https://opencollective.com/fixture-project"}]}"#
        ));
        assert!(configured_channel_present_from_json(
            r#"{"channels":[{"id":"buy_me_a_coffee","enabled":true,"url":"https://buymeacoffee.com/fixtureuser"}]}"#
        ));
        for invalid in [
            r#"{"channels":[{"id":"github_sponsors","enabled":true,"url":"http://github.com/sponsors/fixtureuser"}]}"#,
            r#"{"channels":[{"id":"github_sponsors","enabled":true,"url":"https://github.com.evil.test/sponsors/fixtureuser"}]}"#,
            r#"{"channels":[{"id":"github_sponsors","enabled":true,"url":"https://github.com/sponsors/username"}]}"#,
            r#"{"channels":[{"id":"github_sponsors","enabled":true,"url":"https://github.com/sponsors/tbd"}]}"#,
            r#"{"channels":[{"id":"github_sponsors","enabled":true,"url":"https://github.com/sponsors/"}]}"#,
            r#"{"channels":[{"id":"github_sponsors","enabled":false,"url":"https://github.com/sponsors/fixtureuser"}]}"#,
            r#"{"channels":[{"id":"unknown","enabled":true,"url":"https://example.com/fixtureuser"}]}"#,
            r#"{"channels":[{"id":"liberapay","enabled":true,"url":"https://example.com/fixtureuser"}]}"#,
        ] {
            assert!(
                !configured_channel_present_from_json(invalid),
                "unexpected configured channel for {invalid}"
            );
        }
    }

    #[test]
    fn support_prompt_settings_deserialize_partial_and_roundtrip() {
        let partial: SupportPromptSettings =
            serde_json::from_str(r#"{"opt_out":true,"recent_impressions_unix":[5, 7]}"#)
                .expect("partial support settings");
        assert!(partial.opt_out);
        assert_eq!(partial.recent_impressions_unix, vec![5, 7]);
        assert_eq!(partial.first_seen_unix, None);
        assert_eq!(partial.snoozed_until_unix, None);
        assert_eq!(partial.next_eligible_unix, None);

        let full = SupportPromptSettings {
            opt_out: false,
            snoozed_until_unix: Some(100),
            next_eligible_unix: Some(200),
            recent_impressions_unix: vec![10, 20],
            first_seen_unix: Some(1),
        };
        let roundtrip: SupportPromptSettings =
            serde_json::from_str(&serde_json::to_string(&full).expect("serialize"))
                .expect("deserialize");
        assert_eq!(roundtrip, full);
    }
}
