//! Pure, deterministic auto-fill selection, scoring and pre-playback removal policy.
//!
//! This module contains no I/O, clocks or randomness. Inputs are explicit (candidate pool,
//! likes, history, current/pending exclusions) so selection can be replayed and property-tested.
//!
//! Ordering tiers (FR-028):
//! 1. **Most-liked artists**: playable tracks with known artist metadata whose artist has at
//!    least one like. Artists rank by summed likes on their known tracks, then distinct likers;
//!    tracks rank by artist preference, track like count, analyzed state/confidence and
//!    least-recently played.
//! 2. **History fallback**: playable history tracks deduplicated by `(provider, source_id)`,
//!    ranked by play frequency, most recent play and like count.
//!
//! Both tiers exclude the last [`AUTOFILL_RECENT_WINDOW`] history entries, current playback and
//! any currently queued/auto-filled key, and break final ties by opaque `(provider, source_id)`
//! order (or a deterministic seeded order when `selection_seed` is non-zero).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// Number of most-recent playback history entries excluded from auto-fill selection.
pub const AUTOFILL_RECENT_WINDOW: usize = 20;
/// Default selection seed: zero selects the documented opaque lexical tie-break.
pub const AUTOFILL_SELECTION_SEED_DEFAULT: u64 = 0;

fn default_enabled() -> bool {
    true
}

fn default_history_play_count() -> u32 {
    1
}

/// Stable opaque track identity `(provider, source_id)`.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TrackKey {
    /// Media provider key (`local`, `youtube`, `soundcloud`, ...).
    pub provider: String,
    /// Provider-specific source identifier.
    pub source_id: String,
}

impl TrackKey {
    /// Builds a track key.
    #[must_use]
    pub fn new(provider: impl Into<String>, source_id: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            source_id: source_id.into(),
        }
    }

    /// Whether both provider and source id are non-empty after trimming.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        !self.provider.trim().is_empty() && !self.source_id.trim().is_empty()
    }
}

/// Analysis readiness of a candidate track.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoFillAnalysisState {
    /// Analysis has not completed yet.
    #[default]
    Pending,
    /// Analysis completed successfully.
    Analyzed,
    /// Analysis failed permanently; the track is not eligible.
    Failed,
}

impl AutoFillAnalysisState {
    /// Whether analysis completed.
    #[must_use]
    pub const fn is_analyzed(self) -> bool {
        matches!(self, Self::Analyzed)
    }

    /// Whether analysis failed.
    #[must_use]
    pub const fn is_failed(self) -> bool {
        matches!(self, Self::Failed)
    }
}

/// Like totals for one track used by artist/track scoring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackLikeStats {
    /// Total likes across all participants.
    pub like_count: u32,
    /// Number of distinct participants who liked the track.
    pub distinct_likers: u32,
}

impl TrackLikeStats {
    /// Builds explicit like totals.
    #[must_use]
    pub const fn new(like_count: u32, distinct_likers: u32) -> Self {
        Self {
            like_count,
            distinct_likers,
        }
    }

    /// Builds stats when only the like count is known (one liker per like).
    #[must_use]
    pub const fn from_like_count(like_count: u32) -> Self {
        Self {
            like_count,
            distinct_likers: like_count,
        }
    }
}

/// One playable candidate in the auto-fill pool.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutoFillCandidate {
    /// Media provider key.
    pub provider: String,
    /// Provider-specific source identifier.
    pub source_id: String,
    /// Human-readable title.
    pub title: String,
    /// Artist metadata when known.
    #[serde(default)]
    pub artist: Option<String>,
    /// Whether local file exists or cached/online provider is currently playable.
    pub playable: bool,
    /// Analysis state of the track.
    #[serde(default)]
    pub analysis_state: AutoFillAnalysisState,
    /// Analysis confidence in `0.0..=1.0` when analyzed.
    #[serde(default)]
    pub analysis_confidence: f32,
}

impl AutoFillCandidate {
    /// Track identity key.
    #[must_use]
    pub fn key(&self) -> TrackKey {
        TrackKey::new(self.provider.clone(), self.source_id.clone())
    }

    /// Clamped analysis confidence (non-finite values become `0.0`).
    #[must_use]
    pub fn sanitized_confidence(&self) -> f32 {
        if self.analysis_confidence.is_finite() {
            self.analysis_confidence.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Confidence used for scoring (unanalyzed tracks contribute zero confidence).
    #[must_use]
    fn scoring_confidence(&self) -> f32 {
        if self.analysis_state.is_analyzed() {
            self.sanitized_confidence()
        } else {
            0.0
        }
    }
}

/// One playback history entry (multiple entries for the same track count as plays).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoFillHistoryEntry {
    /// Media provider key.
    pub provider: String,
    /// Provider-specific source identifier.
    pub source_id: String,
    /// Playback timestamp in Unix seconds.
    pub played_at_secs: u64,
    /// Number of plays represented by this entry (defaults to 1).
    #[serde(default = "default_history_play_count")]
    pub play_count: u32,
}

impl AutoFillHistoryEntry {
    /// Builds a single-play history entry.
    #[must_use]
    pub fn new(
        provider: impl Into<String>,
        source_id: impl Into<String>,
        played_at_secs: u64,
    ) -> Self {
        Self {
            provider: provider.into(),
            source_id: source_id.into(),
            played_at_secs,
            play_count: 1,
        }
    }

    /// Track identity key.
    #[must_use]
    pub fn key(&self) -> TrackKey {
        TrackKey::new(self.provider.clone(), self.source_id.clone())
    }
}

/// Complete input for [`select_auto_fill`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutoFillInput {
    /// Candidate tracks with playability, metadata and analysis state.
    pub candidates: Vec<AutoFillCandidate>,
    /// Likes keyed by opaque track key.
    #[serde(default)]
    pub likes: BTreeMap<TrackKey, TrackLikeStats>,
    /// Playback history entries.
    #[serde(default)]
    pub history: Vec<AutoFillHistoryEntry>,
    /// Current playback key, when playing.
    #[serde(default)]
    pub current: Option<TrackKey>,
    /// Currently queued / pending proposal / pending auto-fill keys.
    #[serde(default)]
    pub pending: Vec<TrackKey>,
    /// Host setting `auto_fill_enabled` (default enabled).
    #[serde(default = "default_enabled")]
    pub auto_fill_enabled: bool,
    /// Optional deterministic randomization seed; zero keeps the documented lexical tie-break.
    #[serde(default)]
    pub selection_seed: u64,
}

impl Default for AutoFillInput {
    fn default() -> Self {
        Self {
            candidates: Vec::new(),
            likes: BTreeMap::new(),
            history: Vec::new(),
            current: None,
            pending: Vec::new(),
            auto_fill_enabled: true,
            selection_seed: AUTOFILL_SELECTION_SEED_DEFAULT,
        }
    }
}

/// Ranking tier of an auto-fill choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoFillTier {
    /// Fallback to playable history tracks.
    HistoryFallback,
    /// Preferred most-liked-artist tier.
    LikedArtist,
}

/// Why a candidate was selected (useful for audit/notification detail).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AutoFillReason {
    /// Selected from the most-liked-artist tier.
    LikedArtist {
        /// Summed likes across the artist's known tracks.
        artist_like_total: u64,
        /// Summed distinct likers across the artist's known tracks.
        artist_distinct_likers: u64,
        /// Candidate track like count.
        track_like_count: u32,
    },
    /// Selected from the history fallback tier.
    HistoryFallback {
        /// Summed play frequency for the track.
        play_frequency: u32,
        /// Most recent playback timestamp.
        last_played_secs: Option<u64>,
        /// Candidate track like count.
        track_like_count: u32,
    },
}

/// Deterministic score snapshot used for ranking and replacement comparisons.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutoFillScore {
    /// Selected tier.
    pub tier: AutoFillTier,
    /// Summed likes for the candidate's artist (liked tier only).
    pub artist_like_total: u64,
    /// Summed distinct likers for the candidate's artist (liked tier only).
    pub artist_distinct_likers: u64,
    /// Candidate track like count.
    pub track_like_count: u32,
    /// Whether the candidate analysis is complete.
    pub analyzed: bool,
    /// Clamped analysis confidence (zero when not analyzed).
    pub analysis_confidence: f32,
    /// Most recent playback timestamp from history.
    pub last_played_secs: Option<u64>,
    /// Total play frequency from history.
    pub play_frequency: u32,
}

/// Selected auto-fill track with explainable score metadata.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AutoFillChoice {
    /// Media provider key.
    pub provider: String,
    /// Provider-specific source identifier.
    pub source_id: String,
    /// Human-readable title.
    pub title: String,
    /// Artist metadata when known.
    pub artist: Option<String>,
    /// Why this candidate won.
    pub score_reason: AutoFillReason,
    /// Deterministic score snapshot.
    pub score: AutoFillScore,
}

impl AutoFillChoice {
    /// Track identity key.
    #[must_use]
    pub fn key(&self) -> TrackKey {
        TrackKey::new(self.provider.clone(), self.source_id.clone())
    }
}

/// Aggregated liked-artist score over known tracks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LikedArtistScore {
    /// Normalized artist key (trimmed, collapsed spaces, lowercase).
    pub artist_key: String,
    /// Sum of `like_count` across the artist's known tracks.
    pub like_total: u64,
    /// Sum of distinct likers across the artist's known tracks.
    pub distinct_likers: u64,
    /// Number of artist tracks with at least one like.
    pub liked_tracks: u32,
    /// Highest single-track like count for the artist.
    pub top_track_likes: u32,
}

/// Aggregated history score for one track key.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryScore {
    /// Summed play frequency.
    pub play_frequency: u32,
    /// Most recent play timestamp.
    pub last_played_secs: Option<u64>,
    /// Number of raw history entries for this key.
    pub entries: u32,
}

/// Normalizes artist metadata for grouping: trimmed, collapsed whitespace and lowercase.
#[must_use]
pub fn normalize_artist_key(artist: &str) -> Option<String> {
    let mut normalized = String::new();
    let mut pending_space = false;
    for character in artist.trim().chars() {
        if character.is_whitespace() {
            pending_space = !normalized.is_empty();
            continue;
        }
        if pending_space {
            normalized.push(' ');
            pending_space = false;
        }
        for lower in character.to_lowercase() {
            normalized.push(lower);
        }
    }
    let normalized = normalized.trim().to_owned();
    (!normalized.is_empty()).then_some(normalized)
}

fn normalize_candidates(candidates: &[AutoFillCandidate]) -> Vec<AutoFillCandidate> {
    let mut sorted = candidates.to_vec();
    sorted.sort_by(|left, right| {
        left.key()
            .cmp(&right.key())
            .then_with(|| right.playable.cmp(&left.playable))
            .then_with(|| {
                left.analysis_state
                    .is_failed()
                    .cmp(&right.analysis_state.is_failed())
            })
            .then_with(|| {
                right
                    .analysis_state
                    .is_analyzed()
                    .cmp(&left.analysis_state.is_analyzed())
            })
            .then_with(|| {
                right
                    .sanitized_confidence()
                    .total_cmp(&left.sanitized_confidence())
            })
            .then_with(|| left.title.cmp(&right.title))
            .then_with(|| left.artist.cmp(&right.artist))
    });
    let mut deduped = Vec::with_capacity(sorted.len());
    for candidate in sorted {
        if deduped
            .last()
            .is_none_or(|previous: &AutoFillCandidate| previous.key() != candidate.key())
        {
            deduped.push(candidate);
        }
    }
    deduped
}

/// Aggregates likes per normalized artist across the known candidate tracks.
#[must_use]
pub fn liked_artist_scores(
    candidates: &[AutoFillCandidate],
    likes: &BTreeMap<TrackKey, TrackLikeStats>,
) -> BTreeMap<String, LikedArtistScore> {
    let mut scores: BTreeMap<String, LikedArtistScore> = BTreeMap::new();
    for candidate in normalize_candidates(candidates) {
        let Some(artist_key) = candidate.artist.as_deref().and_then(normalize_artist_key) else {
            continue;
        };
        let stats = likes.get(&candidate.key()).copied().unwrap_or_default();
        let distinct = stats.distinct_likers.max(u32::from(stats.like_count > 0));
        let entry = scores
            .entry(artist_key.clone())
            .or_insert_with(move || LikedArtistScore {
                artist_key,
                like_total: 0,
                distinct_likers: 0,
                liked_tracks: 0,
                top_track_likes: 0,
            });
        entry.like_total = entry.like_total.saturating_add(u64::from(stats.like_count));
        entry.distinct_likers = entry.distinct_likers.saturating_add(u64::from(distinct));
        if stats.like_count > 0 {
            entry.liked_tracks = entry.liked_tracks.saturating_add(1);
        }
        entry.top_track_likes = entry.top_track_likes.max(stats.like_count);
    }
    scores
}

/// Aggregates play frequency and most-recent timestamp per `(provider, source_id)`.
#[must_use]
pub fn history_scores(history: &[AutoFillHistoryEntry]) -> BTreeMap<TrackKey, HistoryScore> {
    let mut scores: BTreeMap<TrackKey, HistoryScore> = BTreeMap::new();
    for entry in history {
        let key = entry.key();
        if !key.is_valid() {
            continue;
        }
        let score = scores.entry(key).or_default();
        score.play_frequency = score.play_frequency.saturating_add(entry.play_count.max(1));
        score.last_played_secs = Some(
            score
                .last_played_secs
                .map_or(entry.played_at_secs, |current| {
                    current.max(entry.played_at_secs)
                }),
        );
        score.entries = score.entries.saturating_add(1);
    }
    scores
}

/// Returns the keys appearing in the most recent `window` playback entries.
///
/// Ties on timestamps are ordered by opaque `(provider, source_id)` so the result is independent
/// of input permutation.
#[must_use]
pub fn recent_history_keys(history: &[AutoFillHistoryEntry], window: usize) -> BTreeSet<TrackKey> {
    let mut entries: Vec<&AutoFillHistoryEntry> = history
        .iter()
        .filter(|entry| entry.key().is_valid())
        .collect();
    entries.sort_by(|left, right| {
        right
            .played_at_secs
            .cmp(&left.played_at_secs)
            .then_with(|| left.provider.cmp(&right.provider))
            .then_with(|| left.source_id.cmp(&right.source_id))
            .then_with(|| right.play_count.cmp(&left.play_count))
    });
    entries
        .into_iter()
        .take(window)
        .map(AutoFillHistoryEntry::key)
        .collect()
}

/// Returns whether `key` is excluded by the recent-repeat/current/pending rules.
#[must_use]
pub fn is_recent_repeat(
    key: &TrackKey,
    history: &[AutoFillHistoryEntry],
    current: Option<&TrackKey>,
    pending: &[TrackKey],
) -> bool {
    if current == Some(key) || pending.iter().any(|candidate| candidate == key) {
        return true;
    }
    recent_history_keys(history, AUTOFILL_RECENT_WINDOW).contains(key)
}

fn excluded_keys(input: &AutoFillInput) -> BTreeSet<TrackKey> {
    let mut excluded = recent_history_keys(&input.history, AUTOFILL_RECENT_WINDOW);
    if let Some(current) = &input.current
        && current.is_valid()
    {
        excluded.insert(current.clone());
    }
    for pending in &input.pending {
        if pending.is_valid() {
            excluded.insert(pending.clone());
        }
    }
    excluded
}

fn candidate_eligible(candidate: &AutoFillCandidate, excluded: &BTreeSet<TrackKey>) -> bool {
    let key = candidate.key();
    key.is_valid()
        && candidate.playable
        && !candidate.analysis_state.is_failed()
        && !excluded.contains(&key)
}

fn cmp_older_better(left: Option<u64>, right: Option<u64>) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => b.cmp(&a),
    }
}

fn cmp_newer_better(left: Option<u64>, right: Option<u64>) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (Some(a), Some(b)) => a.cmp(&b),
    }
}

/// Compares two scores; returns [`Ordering::Greater`] when `left` is the better auto-fill choice.
///
/// Both tiers rank higher-is-better except the liked-artist "least-recently played" and history
/// "most recent play" recency directions, which are handled per tier. Final opaque key ties are
/// not considered here; use [`compare_auto_fill_choices`] for a full ranking.
#[must_use]
pub fn compare_auto_fill_scores(left: &AutoFillScore, right: &AutoFillScore) -> Ordering {
    let tier_order = left.tier.cmp(&right.tier);
    if tier_order != Ordering::Equal {
        return tier_order;
    }
    match left.tier {
        AutoFillTier::LikedArtist => left
            .artist_like_total
            .cmp(&right.artist_like_total)
            .then_with(|| {
                left.artist_distinct_likers
                    .cmp(&right.artist_distinct_likers)
            })
            .then_with(|| left.track_like_count.cmp(&right.track_like_count))
            .then_with(|| left.analyzed.cmp(&right.analyzed))
            .then_with(|| {
                left.analysis_confidence
                    .total_cmp(&right.analysis_confidence)
            })
            .then_with(|| cmp_older_better(left.last_played_secs, right.last_played_secs)),
        AutoFillTier::HistoryFallback => left
            .play_frequency
            .cmp(&right.play_frequency)
            .then_with(|| cmp_newer_better(left.last_played_secs, right.last_played_secs))
            .then_with(|| left.track_like_count.cmp(&right.track_like_count))
            .then_with(|| left.analyzed.cmp(&right.analyzed))
            .then_with(|| {
                left.analysis_confidence
                    .total_cmp(&right.analysis_confidence)
            }),
    }
}

fn fnv1a_key_hash(key: &TrackKey) -> u64 {
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in key.provider.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash ^= 0xff;
    hash = hash.wrapping_mul(PRIME);
    for byte in key.source_id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

fn splitmix64(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

/// Compares final tie-break keys: returns `Greater` when `left` should win.
fn compare_tie_break(left: &TrackKey, right: &TrackKey, seed: u64) -> Ordering {
    if seed != AUTOFILL_SELECTION_SEED_DEFAULT {
        let left_hash = splitmix64(seed ^ fnv1a_key_hash(left));
        let right_hash = splitmix64(seed ^ fnv1a_key_hash(right));
        if left_hash != right_hash {
            return right_hash.cmp(&left_hash);
        }
    }
    // Lexicographically smaller opaque key wins.
    right.cmp(left)
}

/// Compares two choices including opaque deterministic tie-break; `Greater` means `left` wins.
#[must_use]
pub fn compare_auto_fill_choices(
    left: &AutoFillChoice,
    right: &AutoFillChoice,
    seed: u64,
) -> Ordering {
    compare_auto_fill_scores(&left.score, &right.score)
        .then_with(|| compare_tie_break(&left.key(), &right.key(), seed))
}

/// Returns whether `candidate` has a strictly higher score than `current` (ignoring key ties).
#[must_use]
pub fn is_strictly_better_auto_fill_score(
    candidate: &AutoFillScore,
    current: &AutoFillScore,
) -> bool {
    compare_auto_fill_scores(candidate, current) == Ordering::Greater
}

fn consider_choice(best: &mut Option<AutoFillChoice>, candidate: AutoFillChoice, seed: u64) {
    let replace = match best.as_ref() {
        None => true,
        Some(current) => compare_auto_fill_choices(&candidate, current, seed) == Ordering::Greater,
    };
    if replace {
        *best = Some(candidate);
    }
}

fn build_choice(
    candidate: &AutoFillCandidate,
    score: AutoFillScore,
    reason: AutoFillReason,
) -> AutoFillChoice {
    AutoFillChoice {
        provider: candidate.provider.clone(),
        source_id: candidate.source_id.clone(),
        title: candidate.title.clone(),
        artist: candidate.artist.clone(),
        score_reason: reason,
        score,
    }
}

/// Selects at most one deterministic auto-fill candidate, or `None` when disabled/no candidate
/// remains eligible.
#[must_use]
pub fn select_auto_fill(input: &AutoFillInput) -> Option<AutoFillChoice> {
    if !input.auto_fill_enabled {
        return None;
    }
    let candidates = normalize_candidates(&input.candidates);
    let excluded = excluded_keys(input);
    let artist_scores = liked_artist_scores(&candidates, &input.likes);
    let history_scores = history_scores(&input.history);
    let seed = input.selection_seed;

    let mut best: Option<AutoFillChoice> = None;
    for candidate in &candidates {
        if !candidate_eligible(candidate, &excluded) {
            continue;
        }
        let Some(artist_key) = candidate.artist.as_deref().and_then(normalize_artist_key) else {
            continue;
        };
        let Some(artist) = artist_scores.get(&artist_key) else {
            continue;
        };
        if artist.like_total == 0 {
            continue;
        }
        let key = candidate.key();
        let stats = input.likes.get(&key).copied().unwrap_or_default();
        let last_played_secs = history_scores
            .get(&key)
            .and_then(|history| history.last_played_secs);
        let analyzed = candidate.analysis_state.is_analyzed();
        let score = AutoFillScore {
            tier: AutoFillTier::LikedArtist,
            artist_like_total: artist.like_total,
            artist_distinct_likers: artist.distinct_likers,
            track_like_count: stats.like_count,
            analyzed,
            analysis_confidence: candidate.scoring_confidence(),
            last_played_secs,
            play_frequency: 0,
        };
        let reason = AutoFillReason::LikedArtist {
            artist_like_total: artist.like_total,
            artist_distinct_likers: artist.distinct_likers,
            track_like_count: stats.like_count,
        };
        let choice = build_choice(candidate, score, reason);
        consider_choice(&mut best, choice, seed);
    }
    if best.is_some() {
        return best;
    }

    for candidate in &candidates {
        if !candidate_eligible(candidate, &excluded) {
            continue;
        }
        let key = candidate.key();
        let Some(history) = history_scores.get(&key) else {
            continue;
        };
        let stats = input.likes.get(&key).copied().unwrap_or_default();
        let analyzed = candidate.analysis_state.is_analyzed();
        let score = AutoFillScore {
            tier: AutoFillTier::HistoryFallback,
            artist_like_total: 0,
            artist_distinct_likers: 0,
            track_like_count: stats.like_count,
            analyzed,
            analysis_confidence: candidate.scoring_confidence(),
            last_played_secs: history.last_played_secs,
            play_frequency: history.play_frequency,
        };
        let reason = AutoFillReason::HistoryFallback {
            play_frequency: history.play_frequency,
            last_played_secs: history.last_played_secs,
            track_like_count: stats.like_count,
        };
        let choice = build_choice(candidate, score, reason);
        consider_choice(&mut best, choice, seed);
    }
    best
}

/// Reason an auto-filled proposal must be removed before playback starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoFillRemovalReason {
    /// A host/guest submitted or left pending a user proposal.
    UserProposal,
    /// A user-added pending track's analysis completed/changed ordering.
    UserTrackAnalysis,
    /// Another library candidate produced a strictly higher auto-fill score.
    BetterCandidate,
}

/// Pure pre-playback removal policy inputs (FR-029).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoFillRemovalPolicy {
    /// An auto-filled proposal is currently pending.
    pub pending_auto_filled: bool,
    /// Playback or transition has attached/started; the auto-fill is no longer removable.
    pub playback_started: bool,
    /// A host/guest user submission happened since the proposal.
    pub user_proposal_submitted: bool,
    /// A user proposal is currently pending.
    pub user_proposal_pending: bool,
    /// A user-added pending track analysis completed or changed ordering.
    pub user_track_analysis_changed: bool,
    /// Another library candidate has a strictly higher auto-fill score.
    pub better_candidate_available: bool,
    /// A better-candidate replacement was already used once for this empty transition.
    pub replacement_already_used: bool,
}

impl AutoFillRemovalPolicy {
    /// Evaluates the pre-playback removal rules.
    #[must_use]
    pub fn decide(&self) -> Option<AutoFillRemovalReason> {
        if !self.pending_auto_filled || self.playback_started {
            return None;
        }
        if self.user_proposal_submitted || self.user_proposal_pending {
            return Some(AutoFillRemovalReason::UserProposal);
        }
        if self.user_track_analysis_changed {
            return Some(AutoFillRemovalReason::UserTrackAnalysis);
        }
        if self.better_candidate_available {
            return Some(AutoFillRemovalReason::BetterCandidate);
        }
        None
    }

    /// Whether the coordinator may replace the removed proposal with one better candidate.
    #[must_use]
    pub fn replacement_allowed(&self, reason: AutoFillRemovalReason) -> bool {
        matches!(reason, AutoFillRemovalReason::BetterCandidate) && !self.replacement_already_used
    }
}

/// Evaluates whether an auto-filled proposal must be removed before playback starts.
#[must_use]
pub fn should_remove_auto_fill(policy: &AutoFillRemovalPolicy) -> Option<AutoFillRemovalReason> {
    policy.decide()
}

/// Compact compatibility predicate: remove when a user submitted or a strictly better analysis
/// arrived for a still-pending auto-fill proposal.
#[must_use]
pub const fn should_remove_before_playback(
    pending_auto: bool,
    user_submitted: bool,
    better_analysis: bool,
) -> bool {
    pending_auto && (user_submitted || better_analysis)
}

/// Whether a removal reason permits one optional replacement candidate.
#[must_use]
pub const fn should_replace_auto_fill(
    reason: AutoFillRemovalReason,
    replacement_already_used: bool,
) -> bool {
    matches!(reason, AutoFillRemovalReason::BetterCandidate) && !replacement_already_used
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(
        provider: &str,
        source_id: &str,
        title: &str,
        artist: Option<&str>,
        playable: bool,
    ) -> AutoFillCandidate {
        AutoFillCandidate {
            provider: provider.to_owned(),
            source_id: source_id.to_owned(),
            title: title.to_owned(),
            artist: artist.map(str::to_owned),
            playable,
            analysis_state: AutoFillAnalysisState::Pending,
            analysis_confidence: 0.0,
        }
    }

    fn like(like_count: u32, distinct_likers: u32) -> TrackLikeStats {
        TrackLikeStats::new(like_count, distinct_likers)
    }

    #[test]
    fn liked_artist_primary_beats_history_and_breaks_ties() {
        let mut input = AutoFillInput {
            candidates: vec![
                {
                    let mut c = candidate("local", "a", "Artist A Song", Some("Artist A"), true);
                    c.analysis_state = AutoFillAnalysisState::Analyzed;
                    c.analysis_confidence = 0.8;
                    c
                },
                candidate("local", "b", "Artist B Song", Some("Artist B"), true),
                candidate("youtube", "h", "History Song", Some("History Artist"), true),
            ],
            ..AutoFillInput::default()
        };
        input.likes.insert(TrackKey::new("local", "a"), like(2, 1));
        input.likes.insert(TrackKey::new("local", "b"), like(3, 1));
        input
            .likes
            .insert(TrackKey::new("local", "other"), like(5, 2));
        // History has a very frequent track, but liked-artist tier must win.
        input.history = vec![
            AutoFillHistoryEntry::new("youtube", "h", 10),
            AutoFillHistoryEntry::new("youtube", "h", 20),
            AutoFillHistoryEntry::new("youtube", "h", 30),
        ];
        // Artist A has another known track with likes making its artist total 6.
        input.candidates.push(AutoFillCandidate {
            analysis_state: AutoFillAnalysisState::Failed,
            ..candidate("local", "a2", "Artist A Deep Cut", Some("artist  a"), false)
        });
        input.likes.insert(TrackKey::new("local", "a2"), like(4, 2));

        let choice = select_auto_fill(&input).expect("liked artist candidate");
        assert_eq!(choice.provider, "local");
        assert_eq!(choice.source_id, "a");
        assert_eq!(choice.score.tier, AutoFillTier::LikedArtist);
        match choice.score_reason {
            AutoFillReason::LikedArtist {
                artist_like_total,
                artist_distinct_likers,
                track_like_count,
            } => {
                assert_eq!(artist_like_total, 6);
                assert_eq!(artist_distinct_likers, 3);
                assert_eq!(track_like_count, 2);
            }
            other => panic!("unexpected reason {other:?}"),
        }
    }

    fn push_recent_filler(history: &mut Vec<AutoFillHistoryEntry>) {
        for index in 0..AUTOFILL_RECENT_WINDOW {
            history.push(AutoFillHistoryEntry::new(
                "youtube",
                format!("filler-{index}"),
                1_000 + index as u64,
            ));
        }
    }

    #[test]
    fn history_fallback_orders_by_frequency_recency_and_likes() {
        let mut input = AutoFillInput {
            candidates: vec![
                candidate("youtube", "freq", "Frequent", None, true),
                candidate("youtube", "recent", "Recent", None, true),
                candidate("youtube", "liked", "Liked", None, true),
            ],
            ..AutoFillInput::default()
        };
        input.history = vec![
            AutoFillHistoryEntry::new("youtube", "freq", 1),
            AutoFillHistoryEntry::new("youtube", "freq", 2),
            AutoFillHistoryEntry::new("youtube", "freq", 3),
            AutoFillHistoryEntry::new("youtube", "recent", 10),
            AutoFillHistoryEntry::new("youtube", "liked", 5),
        ];
        push_recent_filler(&mut input.history);
        input
            .likes
            .insert(TrackKey::new("youtube", "liked"), like(9, 4));
        let choice = select_auto_fill(&input).expect("history fallback");
        assert_eq!(choice.source_id, "freq");

        // Equal frequency: most recent wins.
        input.history = vec![
            AutoFillHistoryEntry::new("youtube", "recent", 50),
            AutoFillHistoryEntry::new("youtube", "liked", 40),
        ];
        push_recent_filler(&mut input.history);
        let choice = select_auto_fill(&input).expect("recent history fallback");
        assert_eq!(choice.source_id, "recent");

        // Equal frequency and recency: like count breaks the tie.
        input.history = vec![
            AutoFillHistoryEntry::new("youtube", "recent", 50),
            AutoFillHistoryEntry::new("youtube", "liked", 50),
        ];
        push_recent_filler(&mut input.history);
        let choice = select_auto_fill(&input).expect("liked history fallback");
        assert_eq!(choice.source_id, "liked");
        assert_eq!(choice.score.tier, AutoFillTier::HistoryFallback);
    }

    #[test]
    fn recent_window_current_pending_failed_and_unplayable_are_excluded() {
        let candidates: Vec<AutoFillCandidate> = (0..25)
            .map(|index| {
                candidate(
                    "youtube",
                    &format!("t{index}"),
                    &format!("Track {index}"),
                    None,
                    true,
                )
            })
            .collect();
        let mut history: Vec<AutoFillHistoryEntry> = (0..20)
            .map(|index| {
                AutoFillHistoryEntry::new("youtube", format!("t{index}"), 100 + index as u64)
            })
            .collect();
        // A track older than the last 20 entries stays eligible.
        history.push(AutoFillHistoryEntry::new("youtube", "t24", 1));
        let mut input = AutoFillInput {
            candidates,
            history,
            current: Some(TrackKey::new("youtube", "t24")),
            pending: vec![TrackKey::new("youtube", "t23")],
            ..AutoFillInput::default()
        };
        assert!(select_auto_fill(&input).is_none());

        input.current = None;
        input.pending.clear();
        // Every recent key is excluded, the only older key is t24 and is now eligible.
        let choice = select_auto_fill(&input).expect("t24 eligible");
        assert_eq!(choice.source_id, "t24");
        for index in 0..20 {
            assert!(is_recent_repeat(
                &TrackKey::new("youtube", format!("t{index}")),
                &input.history,
                None,
                &[]
            ));
        }
        assert!(is_recent_repeat(
            &TrackKey::new("youtube", "t19"),
            &input.history,
            None,
            &[]
        ));
        assert!(!is_recent_repeat(
            &TrackKey::new("youtube", "t24"),
            &input.history,
            None,
            &[]
        ));

        // Failed or unplayable tracks are never selected.
        let mut filtered = AutoFillInput {
            candidates: vec![
                {
                    let mut c = candidate("youtube", "x", "Failed", None, true);
                    c.analysis_state = AutoFillAnalysisState::Failed;
                    c
                },
                candidate("youtube", "y", "Missing", None, false),
            ],
            history: vec![
                AutoFillHistoryEntry::new("youtube", "x", 1),
                AutoFillHistoryEntry::new("youtube", "y", 1),
            ],
            ..AutoFillInput::default()
        };
        assert!(select_auto_fill(&filtered).is_none());
        filtered.auto_fill_enabled = false;
        filtered
            .candidates
            .push(candidate("youtube", "z", "Playable", None, true));
        filtered
            .history
            .push(AutoFillHistoryEntry::new("youtube", "z", 1));
        assert!(select_auto_fill(&filtered).is_none());
    }

    #[test]
    fn final_tie_break_is_opaque_and_seeded_variants_are_deterministic() {
        let candidates = vec![
            candidate("local", "b", "B", None, true),
            candidate("local", "a", "A", None, true),
            candidate("youtube", "z", "Z", None, true),
        ];
        let mut history = vec![
            AutoFillHistoryEntry::new("local", "a", 1),
            AutoFillHistoryEntry::new("local", "b", 1),
            AutoFillHistoryEntry::new("youtube", "z", 1),
        ];
        push_recent_filler(&mut history);
        let input = AutoFillInput {
            candidates,
            history,
            ..AutoFillInput::default()
        };
        let choice = select_auto_fill(&input).expect("selection");
        assert_eq!(choice.provider, "local");
        assert_eq!(choice.source_id, "a");

        let seeded = AutoFillInput {
            selection_seed: 42,
            ..input
        };
        let first = select_auto_fill(&seeded).expect("seeded");
        let second = select_auto_fill(&seeded).expect("seeded repeat");
        assert_eq!(first, second);
        assert!(
            seeded
                .candidates
                .iter()
                .any(|c| c.provider == first.provider && c.source_id == first.source_id)
        );
    }

    #[test]
    fn artist_normalization_groups_case_and_whitespace_variants() {
        assert_eq!(
            normalize_artist_key("  Daft   Punk "),
            Some("daft punk".to_owned())
        );
        assert_eq!(normalize_artist_key(" \t "), None);
        assert_eq!(normalize_artist_key("Ärtist"), Some("ärtist".to_owned()));
    }

    #[test]
    fn removal_policy_covers_user_analysis_better_and_started_playback() {
        let base = AutoFillRemovalPolicy {
            pending_auto_filled: true,
            ..AutoFillRemovalPolicy::default()
        };
        assert_eq!(base.decide(), None);
        assert_eq!(
            AutoFillRemovalPolicy {
                user_proposal_submitted: true,
                ..base
            }
            .decide(),
            Some(AutoFillRemovalReason::UserProposal)
        );
        assert_eq!(
            AutoFillRemovalPolicy {
                user_proposal_pending: true,
                ..base
            }
            .decide(),
            Some(AutoFillRemovalReason::UserProposal)
        );
        assert_eq!(
            AutoFillRemovalPolicy {
                user_track_analysis_changed: true,
                ..base
            }
            .decide(),
            Some(AutoFillRemovalReason::UserTrackAnalysis)
        );
        let better = AutoFillRemovalPolicy {
            better_candidate_available: true,
            ..base
        };
        assert_eq!(
            better.decide(),
            Some(AutoFillRemovalReason::BetterCandidate)
        );
        assert!(better.replacement_allowed(AutoFillRemovalReason::BetterCandidate));
        let used = AutoFillRemovalPolicy {
            replacement_already_used: true,
            ..better
        };
        assert_eq!(used.decide(), Some(AutoFillRemovalReason::BetterCandidate));
        assert!(!used.replacement_allowed(AutoFillRemovalReason::BetterCandidate));

        // Playback started or no pending proposal: never removable.
        for policy in [
            AutoFillRemovalPolicy {
                playback_started: true,
                user_proposal_submitted: true,
                better_candidate_available: true,
                ..base
            },
            AutoFillRemovalPolicy {
                pending_auto_filled: false,
                user_proposal_submitted: true,
                ..base
            },
        ] {
            assert_eq!(policy.decide(), None);
        }
        assert!(should_remove_before_playback(true, true, false));
        assert!(should_remove_before_playback(true, false, true));
        assert!(!should_remove_before_playback(false, true, true));
        assert!(!should_remove_before_playback(true, false, false));
        assert!(should_replace_auto_fill(
            AutoFillRemovalReason::BetterCandidate,
            false
        ));
        assert!(!should_replace_auto_fill(
            AutoFillRemovalReason::UserProposal,
            false
        ));
    }

    #[test]
    fn scores_compare_strictly_for_replacement() {
        let base = AutoFillScore {
            tier: AutoFillTier::LikedArtist,
            artist_like_total: 5,
            artist_distinct_likers: 2,
            track_like_count: 3,
            analyzed: true,
            analysis_confidence: 0.5,
            last_played_secs: Some(100),
            play_frequency: 0,
        };
        let mut better = base.clone();
        better.analysis_confidence = 0.9;
        assert!(is_strictly_better_auto_fill_score(&better, &base));
        assert!(!is_strictly_better_auto_fill_score(&base, &better));
        let mut same = base.clone();
        same.last_played_secs = Some(100);
        assert_eq!(compare_auto_fill_scores(&same, &base), Ordering::Equal);

        let mut older = base.clone();
        older.last_played_secs = Some(50);
        assert!(is_strictly_better_auto_fill_score(&older, &base));
        let mut never = base.clone();
        never.last_played_secs = None;
        assert!(is_strictly_better_auto_fill_score(&never, &older));

        let history_a = AutoFillScore {
            tier: AutoFillTier::HistoryFallback,
            play_frequency: 3,
            last_played_secs: Some(10),
            ..base.clone()
        };
        let history_b = AutoFillScore {
            last_played_secs: Some(20),
            ..history_a.clone()
        };
        assert!(is_strictly_better_auto_fill_score(&history_b, &history_a));
        assert!(is_strictly_better_auto_fill_score(&base, &history_b));
    }
}
