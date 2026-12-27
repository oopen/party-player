//! Acoustic/transition-based ordering helpers for sliding rounds.
//!
//! Ordering is pure and deterministic. It never changes round membership: it only permutes the
//! pending proposals of one round, anchored by the last scheduled track of the previous round
//! (or the currently playing track for the active round).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ids::ProposalId;
use crate::party::Proposal;

/// Analysis features used to rank compatible tracks inside and across rounds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TrackFeatures {
    /// Estimated tempo in beats per minute.
    pub bpm: Option<f64>,
    /// Tempo confidence in `0.0..=1.0`.
    #[serde(default)]
    pub bpm_confidence: f32,
    /// Normalized acoustic/style vector (for example PANNs AudioSet probabilities).
    #[serde(default)]
    pub style_vector: Vec<f32>,
    /// Human-readable style tags for UI/diagnostics.
    #[serde(default)]
    pub style_tags: Vec<String>,
    /// Overall energy in `0.0..=1.0`.
    pub energy: Option<f32>,
    /// Planned intro cut in seconds when this track starts a transition.
    #[serde(default)]
    pub intro_cut_secs: Option<f64>,
    /// Planned outro cut in seconds when this track ends a transition.
    #[serde(default)]
    pub outro_cut_secs: Option<f64>,
    /// Global analysis confidence in `0.0..=1.0`.
    #[serde(default)]
    pub confidence: f32,
    /// Feature source (`local`, `reccobeats`, `dsp`, ...).
    #[serde(default)]
    pub source: String,
}

impl TrackFeatures {
    /// Whether this feature set carries any ordering signal beyond defaults.
    #[must_use]
    pub fn has_signal(&self) -> bool {
        self.bpm.is_some_and(|bpm| bpm.is_finite() && bpm > 0.0)
            || self
                .style_vector
                .iter()
                .any(|value| value.is_finite() && *value != 0.0)
            || self.energy.is_some()
            || self.confidence > 0.0
    }
}

fn finite01(value: f32) -> f64 {
    if value.is_finite() {
        f64::from(value).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn blend_neutral(cost: f64, confidence: f64) -> f64 {
    let confidence = confidence.clamp(0.0, 1.0);
    0.5 * (1.0 - confidence) + cost * confidence
}

fn bpm_cost(a: &TrackFeatures, b: &TrackFeatures) -> f64 {
    let (Some(a_bpm), Some(b_bpm)) = (a.bpm, b.bpm) else {
        return 0.5;
    };
    if !a_bpm.is_finite() || !b_bpm.is_finite() || a_bpm <= 0.0 || b_bpm <= 0.0 {
        return 0.5;
    }
    let diff_pct = (a_bpm - b_bpm).abs() / a_bpm.max(b_bpm) * 100.0;
    let cost = (diff_pct / 12.0).clamp(0.0, 1.0);
    let confidence =
        (f64::from(a.bpm_confidence.max(b.bpm_confidence)) * 0.5 + 0.5).clamp(0.0, 1.0);
    blend_neutral(cost, confidence)
}

fn style_cost(a: &TrackFeatures, b: &TrackFeatures) -> f64 {
    if a.style_vector.is_empty() || b.style_vector.is_empty() {
        return 0.5;
    }
    let len = a.style_vector.len().min(b.style_vector.len());
    if len == 0 {
        return 0.5;
    }
    let mut dot = 0.0_f64;
    let mut norm_a = 0.0_f64;
    let mut norm_b = 0.0_f64;
    for index in 0..len {
        let av = f64::from(a.style_vector[index]);
        let bv = f64::from(b.style_vector[index]);
        if !av.is_finite() || !bv.is_finite() {
            continue;
        }
        dot += av * bv;
        norm_a += av * av;
        norm_b += bv * bv;
    }
    if norm_a <= 1e-12 || norm_b <= 1e-12 {
        return 0.5;
    }
    let cos = (dot / (norm_a.sqrt() * norm_b.sqrt())).clamp(-1.0, 1.0);
    let cost = (1.0 - cos) / 2.0;
    let confidence = ((finite01(a.confidence) + finite01(b.confidence)) / 2.0).max(0.25);
    blend_neutral(cost, confidence)
}

fn energy_cost(a: &TrackFeatures, b: &TrackFeatures) -> f64 {
    match (a.energy, b.energy) {
        (Some(a_energy), Some(b_energy)) if a_energy.is_finite() && b_energy.is_finite() => {
            let confidence = ((finite01(a.confidence) + finite01(b.confidence)) / 2.0).max(0.25);
            blend_neutral(
                (f64::from(a_energy) - f64::from(b_energy))
                    .abs()
                    .clamp(0.0, 1.0),
                confidence,
            )
        }
        _ => 0.5,
    }
}

fn cut_cost(a: &TrackFeatures, b: &TrackFeatures) -> f64 {
    let outro = a.outro_cut_secs.unwrap_or(0.0).max(0.0);
    let intro = b.intro_cut_secs.unwrap_or(0.0).max(0.0);
    ((outro + intro) / 120.0).clamp(0.0, 1.0)
}

/// Normalized transition cost `0.0..=1.0` between two feature sets.
#[must_use]
pub fn transition_cost(a: Option<&TrackFeatures>, b: Option<&TrackFeatures>) -> f64 {
    let (Some(a), Some(b)) = (a, b) else {
        return 0.5;
    };
    let cost = 0.45 * bpm_cost(a, b)
        + 0.30 * style_cost(a, b)
        + 0.15 * energy_cost(a, b)
        + 0.10 * cut_cost(a, b);
    cost.clamp(0.0, 1.0)
}

fn path_cost(
    anchor: Option<&TrackFeatures>,
    order: &[Proposal],
    features: &BTreeMap<ProposalId, TrackFeatures>,
) -> f64 {
    let mut cost = 0.0;
    let mut previous = anchor;
    for proposal in order {
        let current = features.get(&proposal.id);
        cost += transition_cost(previous, current);
        previous = current;
    }
    cost
}

/// Orders pending proposals of one round to minimize adjacent transition cost while preserving
/// every proposal exactly once. Ties break deterministically by submission sequence.
///
/// Uses anchored nearest-neighbor followed by deterministic 2-opt local improvement. The anchor
/// edge is included in the objective, so the first track matches the previous round's last track
/// (or the current track of the active round).
#[must_use]
pub fn order_proposals(
    proposals: &[Proposal],
    anchor: Option<&TrackFeatures>,
    features: &BTreeMap<ProposalId, TrackFeatures>,
) -> Vec<Proposal> {
    if proposals.len() <= 1 {
        return proposals.to_vec();
    }

    let mut remaining: Vec<Proposal> = proposals.to_vec();
    remaining.sort_by_key(|proposal| proposal.submitted_seq);
    let mut ordered: Vec<Proposal> = Vec::with_capacity(remaining.len());
    let mut previous = anchor;

    while !remaining.is_empty() {
        let mut best_index = 0;
        let mut best_key = (f64::INFINITY, u64::MAX);
        for (index, proposal) in remaining.iter().enumerate() {
            let cost = transition_cost(previous, features.get(&proposal.id));
            let key = (cost, proposal.submitted_seq);
            if key.0 < best_key.0
                || (key.0 == best_key.0
                    && (key.1, proposal.id.as_str())
                        < (best_key.1, remaining[best_index].id.as_str()))
            {
                best_index = index;
                best_key = key;
            }
        }
        let next = remaining.remove(best_index);
        previous = features.get(&next.id);
        ordered.push(next);
    }

    if ordered.len() <= 2 {
        return ordered;
    }

    let mut best_cost = path_cost(anchor, &ordered, features);
    for _ in 0..8 {
        let mut improved = false;
        for start in 0..ordered.len() {
            for end in (start + 1)..ordered.len() {
                ordered[start..=end].reverse();
                let candidate_cost = path_cost(anchor, &ordered, features);
                if candidate_cost + 1e-9 < best_cost {
                    best_cost = candidate_cost;
                    improved = true;
                } else {
                    ordered[start..=end].reverse();
                }
            }
        }
        if !improved {
            break;
        }
    }
    ordered
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::ParticipantId;
    use crate::party::TrackRef;

    fn proposal(id: &str, seq: u64) -> Proposal {
        Proposal {
            id: ProposalId::new(id),
            participant: ParticipantId::new("p"),
            track: TrackRef::new("youtube", id),
            submitted_seq: seq,
        }
    }

    fn features(bpm: f64, style: &[f32], energy: f32) -> TrackFeatures {
        TrackFeatures {
            bpm: Some(bpm),
            bpm_confidence: 0.9,
            style_vector: style.to_vec(),
            energy: Some(energy),
            confidence: 0.9,
            ..TrackFeatures::default()
        }
    }

    #[test]
    fn transition_cost_prefers_close_bpm_and_style() {
        let house = features(124.0, &[1.0, 0.0, 0.0], 0.7);
        let house2 = features(126.0, &[0.98, 0.05, 0.0], 0.72);
        let metal = features(170.0, &[0.0, 1.0, 0.0], 0.95);
        assert!(transition_cost(Some(&house), Some(&house2)) < 0.2);
        assert!(
            transition_cost(Some(&house), Some(&house2))
                < transition_cost(Some(&house), Some(&metal))
        );
    }

    #[test]
    fn order_proposals_anchors_first_track_to_previous_last() {
        let p1 = proposal("a", 1);
        let p2 = proposal("b", 2);
        let p3 = proposal("c", 3);
        let mut map = BTreeMap::new();
        map.insert(p1.id.clone(), features(90.0, &[0.0, 0.0, 1.0], 0.4));
        map.insert(p2.id.clone(), features(110.0, &[0.2, 0.8, 0.0], 0.5));
        map.insert(p3.id.clone(), features(127.0, &[1.0, 0.0, 0.0], 0.72));
        let anchor = features(125.0, &[1.0, 0.0, 0.0], 0.7);
        let ordered = order_proposals(&[p1.clone(), p2.clone(), p3.clone()], Some(&anchor), &map);
        // 128 BPM house-like track should start the round after a 125 BPM house anchor.
        assert_eq!(ordered[0].id, p3.id);
        assert_eq!(ordered.len(), 3);
    }

    #[test]
    fn order_without_features_preserves_submission_order() {
        let p1 = proposal("a", 1);
        let p2 = proposal("b", 2);
        let p3 = proposal("c", 3);
        let ordered = order_proposals(
            &[p3.clone(), p1.clone(), p2.clone()],
            None,
            &BTreeMap::new(),
        );
        assert_eq!(
            ordered.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "b", "c"]
        );
    }
}
