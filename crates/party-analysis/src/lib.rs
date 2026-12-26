//! Local analysis pipeline for party-player.
//!
//! - **Beat This!** (ONNX via rten) for beats, downbeats, tempo and grid confidence.
//! - **PANNs MobileNetV2 AudioSet** (ONNX via rten) for style probabilities and tags.
//! - **Pure-Rust DSP** fallback for energy, brightness, bass and onset-autocorrelation BPM.
//! - **ReccoBeats** optional/default enrichment (catalogue features) with cache and circuit breaker.
//! - Validated `.analysis.v1` JSON sidecar cached next to the audio file.

pub mod audio;
pub mod dsp;
pub mod reccobeats;

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use beat_this::{BeatThis, Model, RtenRuntime, Runtime, Tensor, calculate_bpm};
use party_core::TrackFeatures;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::reccobeats::{ReccoClient, ReccoFeatures};

/// Sidecar schema version.
pub const ANALYSIS_VERSION: u32 = 1;

/// Model/dependency version tag stored in the sidecar; bumping it invalidates local caches.
const MODELS_VERSION: &str = "beat-this-small0+panns-mnv2-rten1";

const BEAT_MODEL_FILE: &str = "beat_this_small.onnx";
const BEAT_MODEL_URL: &str =
    "https://raw.githubusercontent.com/danigb/beat-this-rs/main/models/beat_this_small.onnx";
const BEAT_MODEL_SHA: &str = "a5f8d39d989f31859454ba27afe61c5317ca95e4d9373e6853e5361b8937172f";

const MEL_MODEL_FILE: &str = "mel_spectrogram.onnx";
const MEL_MODEL_URL: &str =
    "https://raw.githubusercontent.com/danigb/beat-this-rs/main/models/mel_spectrogram.onnx";
const MEL_MODEL_SHA: &str = "fdd59e65c515331308e4c8841edf99972deca646bdf6197744c2a5b7755e3de9";

const PANNS_MODEL_FILE: &str = "panns_mnv2.onnx";
const PANNS_MODEL_URL: &str =
    "https://huggingface.co/minhducjp/webdonhac-models/resolve/main/panns_mnv2.onnx";
const PANNS_MODEL_SHA: &str = "1e6724b3242f247d16c8e08e3706d54ee1475220c6cc291d07132a4d284671bd";

const AUIDOSET_LABELS: &str = include_str!("../assets/audioset_labels.txt");

/// Runtime options for the analysis engine.
#[derive(Clone, Debug)]
pub struct AnalysisOptions {
    /// Directory where ONNX models are downloaded/cached.
    pub models_dir: PathBuf,
    /// Enable remote ReccoBeats catalogue enrichment (default in Master: true).
    pub reccobeats_enabled: bool,
    /// Enable local Beat This!/PANNs ONNX inference when model files can be obtained.
    pub local_models_enabled: bool,
    /// Reserved for explicit user consent to upload 30s clips; currently unused (catalogue-only).
    pub allow_audio_upload: bool,
}

impl AnalysisOptions {
    /// Default options rooted at `models_dir`.
    #[must_use]
    pub fn new(models_dir: impl Into<PathBuf>) -> Self {
        Self {
            models_dir: models_dir.into(),
            reccobeats_enabled: true,
            local_models_enabled: true,
            allow_audio_upload: false,
        }
    }
}

/// Serialized per-track analysis sidecar and runtime feature source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackAnalysisData {
    pub version: u32,
    pub file_size: u64,
    pub models_version: String,
    pub duration_secs: f64,
    pub bpm: Option<f64>,
    pub bpm_confidence: f32,
    pub beats: Vec<f32>,
    pub downbeats: Vec<f32>,
    pub intro_cue_secs: Option<f64>,
    pub outro_cue_secs: Option<f64>,
    pub energy: Option<f32>,
    pub low_band_energy: f32,
    pub brightness: f32,
    pub style_scores: Vec<f32>,
    pub style_vector: Vec<f32>,
    pub style_tags: Vec<String>,
    pub confidence: f32,
    pub source: String,
}

impl Default for TrackAnalysisData {
    fn default() -> Self {
        Self {
            version: ANALYSIS_VERSION,
            file_size: 0,
            models_version: MODELS_VERSION.to_owned(),
            duration_secs: 0.0,
            bpm: None,
            bpm_confidence: 0.0,
            beats: Vec::new(),
            downbeats: Vec::new(),
            intro_cue_secs: None,
            outro_cue_secs: None,
            energy: None,
            low_band_energy: 0.0,
            brightness: 0.0,
            style_scores: Vec::new(),
            style_vector: Vec::new(),
            style_tags: Vec::new(),
            confidence: 0.0,
            source: "none".to_owned(),
        }
    }
}

impl TrackAnalysisData {
    /// Converts the stored analysis to scheduler ordering features.
    #[must_use]
    pub fn to_track_features(&self) -> TrackFeatures {
        TrackFeatures {
            bpm: self.bpm,
            bpm_confidence: self.bpm_confidence,
            style_vector: self.style_vector.clone(),
            style_tags: self.style_tags.clone(),
            energy: self.energy,
            intro_cut_secs: None,
            outro_cut_secs: None,
            confidence: self.confidence,
            source: self.source.clone(),
        }
    }

    /// Whether the record carries useful local analysis data.
    #[must_use]
    pub fn has_local_analysis(&self) -> bool {
        self.source.contains("local") || self.bpm.is_some() || !self.style_vector.is_empty()
    }
}

type RtenModel = <RtenRuntime as Runtime>::Model;
type BeatEngine = BeatThis<RtenModel>;

/// Stateful local analysis engine (intended to live behind a single worker/Mutex).
pub struct AnalysisEngine {
    options: AnalysisOptions,
    beat_engine: Option<BeatEngine>,
    panns_model: Option<RtenModel>,
    models_attempted: bool,
    models_error: Option<String>,
    recco: ReccoClient,
    labels: Vec<String>,
}

impl AnalysisEngine {
    #[must_use]
    pub fn new(options: AnalysisOptions) -> Self {
        Self {
            options,
            beat_engine: None,
            panns_model: None,
            models_attempted: false,
            models_error: None,
            recco: ReccoClient::new(),
            labels: AUIDOSET_LABELS
                .lines()
                .map(|line| line.trim().to_owned())
                .filter(|line| !line.is_empty())
                .collect(),
        }
    }

    /// Returns the last model bootstrap error, if any.
    #[must_use]
    pub fn models_error(&self) -> Option<&str> {
        self.models_error.as_deref()
    }

    /// Updates the model cache directory (used once the Tauri cache path is known).
    pub fn set_models_dir(&mut self, models_dir: impl Into<PathBuf>) {
        self.options.models_dir = models_dir.into();
        self.reset_models();
    }

    /// Enables/disables ReccoBeats lookups at runtime.
    pub fn set_reccobeats_enabled(&mut self, enabled: bool) {
        self.options.reccobeats_enabled = enabled;
    }

    /// Reloads models on the next analysis attempt.
    pub fn reset_models(&mut self) {
        self.models_attempted = false;
        self.models_error = None;
        self.beat_engine = None;
        self.panns_model = None;
    }

    /// Downloads/loads local ONNX models ahead of time so the first queued track does not pay
    /// model bootstrap latency. Safe to call from a background thread; errors remain non-fatal
    /// and are reported through [`Self::models_error`].
    pub fn warm_models(&mut self) {
        if self.options.local_models_enabled {
            self.ensure_models();
        }
    }

    /// Fetches ReccoBeats features for metadata (cache/circuit-breaker protected).
    pub fn recco_lookup(&mut self, title: &str, artist: Option<&str>) -> Option<ReccoFeatures> {
        if !self.options.reccobeats_enabled {
            return None;
        }
        self.recco.lookup(title, artist)
    }

    /// Metadata-only analysis (ReccoBeats or neutral defaults) when audio is not cached yet.
    #[must_use]
    pub fn metadata_only(&mut self, title: &str, artist: Option<&str>) -> TrackAnalysisData {
        let mut data = TrackAnalysisData::default();
        if let Some(recco) = self.recco_lookup(title, artist) {
            apply_recco(&mut data, &recco);
            data.source = "reccobeats".to_owned();
            data.confidence = 0.5;
        }
        data
    }

    /// Analyzes an audio file (cached sidecar first), using local models + DSP + ReccoBeats.
    pub fn analyze_file(
        &mut self,
        path: &Path,
        title: &str,
        artist: Option<&str>,
    ) -> Result<TrackAnalysisData, String> {
        let metadata = fs::metadata(path).map_err(|error| format!("analysis metadata: {error}"))?;
        let file_size = metadata.len();
        let sidecar = sidecar_path(path);
        if let Ok(text) = fs::read_to_string(&sidecar)
            && let Ok(cached) = serde_json::from_str::<TrackAnalysisData>(&text)
            && cached.version == ANALYSIS_VERSION
            && cached.file_size == file_size
            && cached.models_version == MODELS_VERSION
        {
            return Ok(cached);
        }

        let audio::LoadedAudio {
            samples_32k: audio_32k,
            samples_22k,
        } = audio::load_audio(path, self.options.local_models_enabled)
            .map_err(|error| format!("analysis decode failed: {error}"))?;
        let (base_duration, dsp_features, envelope_cues) = {
            let features = dsp::analyze_mono(&audio_32k, audio::TARGET_SAMPLE_RATE);
            let cues = dsp::heuristic_cues(&audio_32k, audio::TARGET_SAMPLE_RATE);
            (features.duration_secs, features, cues)
        };

        let mut data = TrackAnalysisData {
            version: ANALYSIS_VERSION,
            file_size,
            models_version: MODELS_VERSION.to_owned(),
            duration_secs: base_duration,
            bpm: dsp_features.bpm,
            bpm_confidence: dsp_features.bpm_confidence * 0.5,
            energy: Some(dsp_features.energy),
            low_band_energy: dsp_features.low_band_energy,
            brightness: dsp_features.brightness,
            style_vector: vec![0.0; 12],
            source: "dsp".to_owned(),
            ..TrackAnalysisData::default()
        };
        data.version = ANALYSIS_VERSION;
        data.file_size = file_size;
        data.models_version = MODELS_VERSION.to_owned();
        data.duration_secs = base_duration;
        data.style_vector[0] = dsp_features.energy;
        data.style_vector[6] = dsp_features.brightness;
        data.style_vector[7] = dsp_features.low_band_energy;
        data.confidence = 0.25;

        // Local ONNX models (Beat This! + PANNs AudioSet).
        if self.options.local_models_enabled {
            self.ensure_models();
            let samples_22k = samples_22k.as_deref().unwrap_or(&[]);
            if let Some(result) = self.run_local_models(&audio_32k, samples_22k) {
                if let Some(bpm) = result.bpm {
                    data.bpm = Some(bpm);
                    data.bpm_confidence = result.bpm_confidence;
                }
                data.beats = result.beats;
                data.downbeats = result.downbeats;
                data.intro_cue_secs = result.intro_cue_secs;
                data.outro_cue_secs = result.outro_cue_secs;
                if let Some(energy) = result.energy {
                    data.energy = Some(energy);
                    data.style_vector[0] = energy;
                }
                if !result.style_scores.is_empty() {
                    if let Some(index) = self.labels.iter().position(|label| label == "Music") {
                        let music = result.style_scores.get(index).copied().unwrap_or(0.0);
                        data.style_scores = result.style_scores;
                        data.style_tags = result.style_tags;
                        let _ = music;
                    } else {
                        data.style_scores = result.style_scores;
                        data.style_tags = result.style_tags;
                    }
                    let tags = data.style_tags.clone();
                    for (offset, value) in result.category_scores.iter().enumerate() {
                        if offset + 8 < data.style_vector.len() {
                            data.style_vector[offset + 8] = *value;
                        }
                    }
                    let _ = tags;
                }
                data.source = "local".to_owned();
                data.confidence = result.confidence.max(data.confidence);
            }
        }

        // Cleanup heuristic cues if no beat grid is available (do not hard-cut without grid).
        if !data.downbeats.is_empty() {
            let mut intro = envelope_cues.0;
            let mut outro = envelope_cues.1;
            if let Some(value) = intro {
                intro = Some(dsp::snap_to_grid(value, &data.downbeats));
            }
            if let Some(value) = outro {
                outro = Some(dsp::snap_to_grid(value, &data.downbeats));
            }
            if data.intro_cue_secs.is_none() {
                data.intro_cue_secs = intro;
            }
            if data.outro_cue_secs.is_none() {
                data.outro_cue_secs = outro;
            }
        } else {
            data.intro_cue_secs = None;
            data.outro_cue_secs = None;
        }

        // ReccoBeats enrichment (enabled by default in Master).
        if let Some(recco) = self.recco_lookup(title, artist) {
            apply_recco(&mut data, &recco);
            if data.source == "dsp" || data.source == "none" {
                data.source = "reccobeats".to_owned();
                data.confidence = data.confidence.max(0.5);
            } else if !data.source.contains("reccobeats") {
                data.source.push_str("+reccobeats");
            }
        }

        if let Ok(text) = serde_json::to_string(&data) {
            let tmp = sidecar.with_extension("analysis.v1.tmp");
            if fs::write(&tmp, text).is_ok() {
                let _ = fs::rename(&tmp, &sidecar);
            }
        }
        Ok(data)
    }

    fn ensure_models(&mut self) {
        if self.models_attempted {
            return;
        }
        self.models_attempted = true;
        let result = (|| -> Result<(PathBuf, PathBuf, PathBuf), String> {
            fs::create_dir_all(&self.options.models_dir)
                .map_err(|error| format!("cannot create models dir: {error}"))?;
            let beat = ensure_model(
                &self.options.models_dir,
                BEAT_MODEL_FILE,
                BEAT_MODEL_URL,
                BEAT_MODEL_SHA,
            )?;
            let mel = ensure_model(
                &self.options.models_dir,
                MEL_MODEL_FILE,
                MEL_MODEL_URL,
                MEL_MODEL_SHA,
            )?;
            let panns = ensure_model(
                &self.options.models_dir,
                PANNS_MODEL_FILE,
                PANNS_MODEL_URL,
                PANNS_MODEL_SHA,
            )?;
            Ok((beat, mel, panns))
        })();
        let (beat_path, mel_path, panns_path) = match result {
            Ok(paths) => paths,
            Err(error) => {
                self.models_error = Some(error);
                return;
            }
        };
        match BeatThis::<RtenModel>::new(&RtenRuntime, &mel_path, &beat_path) {
            Ok(engine) => self.beat_engine = Some(engine),
            Err(error) => {
                self.models_error = Some(format!("beat-this model load failed: {error}"));
            }
        }
        match RtenRuntime.load_model(&panns_path) {
            Ok(model) => self.panns_model = Some(model),
            Err(error) => {
                self.models_error = Some(format!("panns model load failed: {error}"));
            }
        }
    }

    fn run_local_models(
        &mut self,
        samples_32k: &[f32],
        samples_22k: &[f32],
    ) -> Option<LocalResult> {
        let mut output = LocalResult::default();
        if let Some(engine) = self.beat_engine.as_mut() {
            match engine.analyze_audio(samples_22k, audio::MODELS_SAMPLE_RATE) {
                Ok(analysis) => {
                    let bpm = calculate_bpm(&analysis).map(f64::from);
                    let downbeats = analysis.downbeats;
                    let beats = analysis.beats;
                    output.bpm = bpm;
                    output.bpm_confidence = if downbeats.len() >= 2 {
                        0.85
                    } else if beats.len() >= 2 {
                        0.65
                    } else {
                        0.35
                    };
                    if let Some(first_downbeat) = downbeats.first() {
                        let (intro, outro) =
                            dsp::heuristic_cues(samples_32k, audio::TARGET_SAMPLE_RATE);
                        output.intro_cue_secs = intro.map(|t| dsp::snap_to_grid(t, &downbeats));
                        output.outro_cue_secs = outro.map(|t| dsp::snap_to_grid(t, &downbeats));
                        let _ = first_downbeat;
                    }
                    output.beats = beats;
                    output.downbeats = downbeats;
                    output.confidence = 0.75;
                }
                Err(error) => {
                    eprintln!("beat-this analysis failed: {error}");
                }
            }
        }
        if let Some(model) = self.panns_model.as_mut() {
            match run_panns(model, samples_32k, &self.labels) {
                Some((probs, tags, categories, energy)) => {
                    output.style_scores = probs;
                    output.style_tags = tags;
                    output.category_scores = categories;
                    output.energy = Some(energy);
                    output.confidence = output.confidence.max(0.72);
                }
                None => {
                    eprintln!("panns analysis returned no probabilities");
                }
            }
        }
        if output.bpm.is_none()
            && output.beats.is_empty()
            && output.style_scores.is_empty()
            && output.energy.is_none()
        {
            None
        } else {
            Some(output)
        }
    }
}

type PannsOutput = (Vec<f32>, Vec<String>, [f32; 4], f32);

fn run_panns(model: &mut RtenModel, samples: &[f32], labels: &[String]) -> Option<PannsOutput> {
    const WINDOW: usize = 160_000; // 10 s at 32 kHz
    // Style is averaged over evenly spaced excerpts: 8 windows (80 s of audio) are plenty for a
    // stable tag vector while keeping CPU cost bounded on low-power ARM party devices.
    const MAX_WINDOWS: usize = 8;
    if samples.is_empty() {
        return None;
    }
    let total_windows = samples.len().div_ceil(WINDOW);
    let window_count = total_windows.clamp(1, MAX_WINDOWS);
    let mut sums = vec![0.0_f32; labels.len()];
    let mut used = 0_usize;
    for window_index in 0..window_count {
        if window_index > 0 {
            // Cooperative pause between inference windows so the UI and audio threads stay
            // responsive on single-core/low-power hosts.
            std::thread::sleep(Duration::from_millis(5));
        }
        let start = if total_windows <= 1 {
            0
        } else {
            window_index * (samples.len().saturating_sub(WINDOW)) / (window_count - 1).max(1)
        };
        let start = start.min(samples.len().saturating_sub(1));
        let mut window = vec![0.0_f32; WINDOW];
        let end = (start + WINDOW).min(samples.len());
        let slice = &samples[start..end];
        window[..slice.len()].copy_from_slice(slice);
        let input = Tensor {
            shape: vec![1, WINDOW],
            data: window,
        };
        let result = match model.run(&[("wave", &input)]) {
            Ok(result) => result,
            Err(error) => {
                eprintln!("panns inference failed: {error}");
                return None;
            }
        };
        let Some(probs) = result.get("probs") else {
            eprintln!(
                "panns output missing probs; keys={:?}",
                result.keys().collect::<Vec<_>>()
            );
            return None;
        };
        if probs.data.len() < sums.len() {
            eprintln!(
                "panns output too small: {} < {}",
                probs.data.len(),
                sums.len()
            );
            return None;
        }
        for (index, value) in sums.iter_mut().enumerate() {
            *value += probs.data[index].max(0.0);
        }
        used += 1;
    }
    if used == 0 {
        return None;
    }
    let probs: Vec<f32> = sums.into_iter().map(|value| value / used as f32).collect();
    let (tags, categories) = classify_style(&probs, labels);
    let energy = category_energy(&categories, &probs);
    Some((probs, tags, categories, energy))
}

#[derive(Default)]
struct LocalResult {
    bpm: Option<f64>,
    bpm_confidence: f32,
    beats: Vec<f32>,
    downbeats: Vec<f32>,
    intro_cue_secs: Option<f64>,
    outro_cue_secs: Option<f64>,
    energy: Option<f32>,
    style_scores: Vec<f32>,
    style_tags: Vec<String>,
    category_scores: [f32; 4],
    confidence: f32,
}

fn apply_recco(data: &mut TrackAnalysisData, recco: &ReccoFeatures) {
    if data.bpm.is_none()
        && let Some(tempo) = recco.tempo
        && tempo.is_finite()
        && (40.0..=220.0).contains(&tempo)
    {
        data.bpm = Some(tempo);
        data.bpm_confidence = data.bpm_confidence.max(0.55);
    }
    if let Some(energy) = recco.energy {
        data.energy = Some(energy.clamp(0.0, 1.0));
        if data.style_vector.len() < 12 {
            data.style_vector.resize(12, 0.0);
        }
        data.style_vector[0] = energy.clamp(0.0, 1.0);
        data.style_vector[1] = recco.valence.unwrap_or(0.5).clamp(0.0, 1.0);
        data.style_vector[2] = recco.danceability.unwrap_or(0.5).clamp(0.0, 1.0);
        data.style_vector[3] = recco.acousticness.unwrap_or(0.0).clamp(0.0, 1.0);
        data.style_vector[4] = recco.instrumentalness.unwrap_or(0.0).clamp(0.0, 1.0);
        data.style_vector[5] = recco.speechiness.unwrap_or(0.0).clamp(0.0, 1.0);
    } else if data.style_vector.len() < 12 {
        data.style_vector.resize(12, 0.0);
        data.style_vector[1] = recco.valence.unwrap_or(0.5).clamp(0.0, 1.0);
        data.style_vector[2] = recco.danceability.unwrap_or(0.5).clamp(0.0, 1.0);
        data.style_vector[3] = recco.acousticness.unwrap_or(0.0).clamp(0.0, 1.0);
        data.style_vector[4] = recco.instrumentalness.unwrap_or(0.0).clamp(0.0, 1.0);
        data.style_vector[5] = recco.speechiness.unwrap_or(0.0).clamp(0.0, 1.0);
    }
}

fn classify_style(probs: &[f32], labels: &[String]) -> (Vec<String>, [f32; 4]) {
    let mut electronic = 0.0_f32;
    let mut hiphop = 0.0_f32;
    let mut rock = 0.0_f32;
    let mut pop = 0.0_f32;
    let mut scored: Vec<(f32, String)> = Vec::new();
    for (index, label) in labels.iter().enumerate() {
        let prob = probs.get(index).copied().unwrap_or(0.0);
        if prob <= 0.0 {
            continue;
        }
        let lower = label.to_lowercase();
        let is_music = lower.contains("music")
            || lower.contains("genre")
            || lower.contains("house")
            || lower.contains("techno")
            || lower.contains("disco")
            || lower.contains("funk")
            || lower.contains("jazz")
            || lower.contains("rock")
            || lower.contains("pop")
            || lower.contains("rap")
            || lower.contains("hip hop")
            || lower.contains("ambient")
            || lower.contains("classical")
            || lower.contains("reggae")
            || lower.contains("country")
            || lower.contains("folk")
            || lower.contains("blues")
            || lower.contains("latin")
            || lower.contains("electronic");
        if !is_music || lower == "music" {
            continue;
        }
        if lower.contains("electronic")
            || lower.contains("house")
            || lower.contains("techno")
            || lower.contains("edm")
            || lower.contains("dubstep")
            || lower.contains("trance")
            || lower.contains("drum and bass")
            || lower.contains("synth")
        {
            electronic = electronic.max(prob);
        } else if lower.contains("hip hop")
            || lower.contains("rap")
            || lower.contains("grime")
            || lower.contains("trap")
        {
            hiphop = hiphop.max(prob);
        } else if lower.contains("rock")
            || lower.contains("metal")
            || lower.contains("punk")
            || lower.contains("grunge")
        {
            rock = rock.max(prob);
        } else {
            pop = pop.max(prob);
        }
        if prob >= 0.03 {
            scored.push((prob, clean_tag(label)));
        }
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut seen = HashSet::new();
    let mut tags = Vec::new();
    for (_, tag) in scored {
        let key = tag.to_lowercase();
        if seen.insert(key) {
            tags.push(tag);
        }
        if tags.len() >= 4 {
            break;
        }
    }
    if tags.is_empty() {
        // Generic fallback if only the "Music" class was detected.
        if let Some(index) = labels.iter().position(|label| label == "Music")
            && probs.get(index).copied().unwrap_or(0.0) > 0.1
        {
            tags.push("Music".to_owned());
        }
    }
    (tags, [electronic, hiphop, rock, pop])
}

fn clean_tag(label: &str) -> String {
    let trimmed = label
        .trim()
        .trim_end_matches(" music")
        .trim_end_matches(" Music")
        .trim();
    if trimmed.is_empty() {
        label.trim().to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn category_energy(categories: &[f32; 4], probs: &[f32]) -> f32 {
    let max = categories.iter().copied().fold(0.0_f32, f32::max);
    let music = probs.iter().copied().fold(0.0_f32, f32::max);
    (max * 0.7 + music * 0.3).clamp(0.0, 1.0)
}

fn ensure_model(dir: &Path, name: &str, url: &str, sha256: &str) -> Result<PathBuf, String> {
    let path = dir.join(name);
    if path.is_file() {
        let bytes =
            fs::read(&path).map_err(|error| format!("cannot read model {name}: {error}"))?;
        if sha256_hex(&bytes) == sha256 {
            return Ok(path);
        }
        let _ = fs::remove_file(&path);
    }
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .http_status_as_error(false)
        .build();
    let agent: ureq::Agent = config.into();
    let mut response = agent
        .get(url)
        .call()
        .map_err(|error| format!("model download failed ({name}): {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "model download failed ({name}): HTTP {}",
            response.status().as_u16()
        ));
    }
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .read_to_end(&mut bytes)
        .map_err(|error| format!("model download read failed ({name}): {error}"))?;
    if sha256_hex(&bytes) != sha256 {
        return Err(format!("model checksum mismatch ({name})"));
    }
    let tmp = dir.join(format!("{name}.part"));
    fs::write(&tmp, &bytes).map_err(|error| format!("cannot write model {name}: {error}"))?;
    fs::rename(&tmp, &path).map_err(|error| format!("cannot install model {name}: {error}"))?;
    Ok(path)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Returns the analysis sidecar path for an audio file.
#[must_use]
pub fn sidecar_path(audio_path: &Path) -> PathBuf {
    let mut name = audio_path.as_os_str().to_os_string();
    name.push(".analysis.v1");
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidecar_path_is_next_to_audio_file() {
        let path = sidecar_path(Path::new("/tmp/audio.webm"));
        assert_eq!(path, PathBuf::from("/tmp/audio.webm.analysis.v1"));
    }

    #[test]
    fn metadata_only_applies_recco_features_shape() {
        let dir = std::env::temp_dir().join(format!("party-analysis-test-{}", std::process::id()));
        let mut engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir,
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let data = engine.metadata_only("Track", Some("Artist"));
        assert_eq!(data.source, "none");
        assert_eq!(data.to_track_features().bpm, None);
    }

    #[test]
    fn analyzes_webm_opus_fixture_without_local_models() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../party-audio/tests/fixtures/opus_stereo_tone.webm");
        let audio_path = dir.path().join("opus_stereo_tone.webm");
        fs::copy(&fixture, &audio_path).expect("copy fixture");
        let mut engine = AnalysisEngine::new(AnalysisOptions {
            models_dir: dir.path().join("models"),
            reccobeats_enabled: false,
            local_models_enabled: false,
            allow_audio_upload: false,
        });
        let data = engine
            .analyze_file(&audio_path, "Tone", None)
            .expect("WebM Opus analysis should succeed");
        assert!(
            (data.duration_secs - 0.5).abs() < 0.1,
            "expected ~0.5s, got {}s",
            data.duration_secs
        );
        assert!(data.energy.is_some(), "energy should be present");
        assert!(
            data.energy.unwrap_or(0.0) > 0.0,
            "energy should be non-zero"
        );
        assert_eq!(data.source, "dsp");
    }

    #[test]
    fn style_classification_keeps_genre_labels_and_categories() {
        let labels: Vec<String> = AUIDOSET_LABELS.lines().map(str::to_owned).collect();
        let mut probs = vec![0.0_f32; labels.len()];
        if let Some(index) = labels.iter().position(|l| l == "House music") {
            probs[index] = 0.9;
        }
        if let Some(index) = labels.iter().position(|l| l == "Electronic dance music") {
            probs[index] = 0.8;
        }
        let (tags, categories) = classify_style(&probs, &labels);
        assert!(tags.iter().any(|tag| tag.contains("House")));
        assert!(categories[0] > 0.5);
    }
}
