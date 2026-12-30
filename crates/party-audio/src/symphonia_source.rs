//! Symphonia 0.6.1 fallback `rodio::Source` for containers/codecs not covered by rodio's
//! built-in Symphonia 0.5 decoder (for example ALAC/M4A, CAF and ADPCM WAV).
//!
//! The Master enables the extended Symphonia features on the workspace dependency, so this
//! fallback keeps local playback aligned with the analysis decoder matrix while leaving the
//! existing rodio path untouched when it already supports a file.

use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rodio::source::SeekError;
use rodio::{ChannelCount, SampleRate, Source};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Time;

/// Decodes `path` with the workspace Symphonia 0.6 feature matrix into interleaved f32 samples.
pub(crate) fn open(path: &Path) -> Result<Box<dyn Source<Item = f32> + Send>, String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|value| value.to_str()) {
        hint.with_extension(extension);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            stream,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|error| error.to_string())?;
    let (track_id, total_duration) = {
        let track = format
            .first_track_known_codec(TrackType::Audio)
            .ok_or_else(|| "no supported audio tracks".to_owned())?;
        let track_id = track.id;
        let audio_params = track
            .codec_params
            .as_ref()
            .and_then(|params| params.audio())
            .ok_or_else(|| "audio track missing codec parameters".to_owned())?;
        let sample_rate = audio_params.sample_rate;
        let channels = audio_params
            .channels
            .as_ref()
            .map(|channels| channels.count())
            .and_then(|count| u16::try_from(count).ok());
        let total_duration = track_duration(track, sample_rate);
        let _ = channels;
        (track_id, total_duration)
    };
    let mut decoder: Box<dyn AudioDecoder> = {
        let track = format
            .tracks()
            .iter()
            .find(|track| track.id == track_id)
            .ok_or_else(|| "audio track disappeared".to_owned())?;
        let audio_params = track
            .codec_params
            .as_ref()
            .and_then(|params| params.audio())
            .ok_or_else(|| "audio track missing codec parameters".to_owned())?;
        symphonia::default::get_codecs()
            .make_audio_decoder(audio_params, &AudioDecoderOptions::default())
            .map_err(|error| format!("decoder init failed: {error}"))?
    };

    let mut pending = Vec::new();
    let mut consecutive_errors = 0_u32;
    let (sample_rate, channels) = loop {
        match format.next_packet() {
            Ok(Some(packet)) => {
                if packet.track_id != track_id {
                    continue;
                }
                match decoder.decode(&packet) {
                    Ok(decoded) => {
                        consecutive_errors = 0;
                        let spec = decoded.spec();
                        let sample_rate = spec.rate();
                        let channels = u16::try_from(spec.channels().count()).unwrap_or(0);
                        pending.clear();
                        decoded.copy_to_vec_interleaved(&mut pending);
                        if !pending.is_empty() {
                            break (sample_rate, channels);
                        }
                    }
                    Err(SymphoniaError::DecodeError(_)) => {
                        consecutive_errors = consecutive_errors.saturating_add(1);
                        if consecutive_errors >= 64 {
                            return Err("too many consecutive decode errors".to_owned());
                        }
                    }
                    Err(SymphoniaError::ResetRequired) => {}
                    Err(error) => return Err(error.to_string()),
                }
            }
            Ok(None) => return Err("no decodable audio packets".to_owned()),
            Err(error) => return Err(error.to_string()),
        }
    };
    if sample_rate == 0 || sample_rate > 384_000 || channels == 0 || channels > 32 {
        return Err(format!(
            "unsupported stream format ({sample_rate} Hz, {channels} channels)"
        ));
    }
    let channel_count =
        ChannelCount::new(channels).unwrap_or_else(|| ChannelCount::new(1).expect("mono"));
    let sample_rate_value = SampleRate::new(sample_rate)
        .unwrap_or_else(|| SampleRate::new(44_100).expect("default sample rate"));
    Ok(Box::new(SymphoniaSource {
        format,
        track_id,
        decoder,
        sample_rate: sample_rate_value,
        channels: channel_count,
        total_duration,
        pending,
        pending_index: 0,
        finished: false,
        consecutive_errors: 0,
    }))
}

fn track_duration(
    track: &symphonia::core::formats::Track,
    sample_rate: Option<u32>,
) -> Option<Duration> {
    if let (Some(time_base), Some(duration)) = (track.time_base, track.duration)
        && let Some(time) = time_base.calc_duration(duration)
    {
        let seconds = time.as_secs_f64();
        if seconds.is_finite() && seconds > 0.0 {
            return Duration::try_from_secs_f64(seconds).ok();
        }
    }
    if let (Some(frames), Some(sample_rate)) = (track.num_frames, sample_rate)
        && sample_rate > 0
    {
        let seconds = frames as f64 / f64::from(sample_rate);
        if seconds.is_finite() && seconds > 0.0 {
            return Duration::try_from_secs_f64(seconds).ok();
        }
    }
    None
}

struct SymphoniaSource {
    format: Box<dyn FormatReader>,
    track_id: u32,
    decoder: Box<dyn AudioDecoder>,
    sample_rate: SampleRate,
    channels: ChannelCount,
    total_duration: Option<Duration>,
    pending: Vec<f32>,
    pending_index: usize,
    finished: bool,
    consecutive_errors: u32,
}

impl SymphoniaSource {
    fn refill(&mut self) -> bool {
        if self.finished {
            return false;
        }
        loop {
            match self.format.next_packet() {
                Ok(Some(packet)) => {
                    if packet.track_id != self.track_id {
                        continue;
                    }
                    match self.decoder.decode(&packet) {
                        Ok(decoded) => {
                            self.consecutive_errors = 0;
                            self.pending.clear();
                            decoded.copy_to_vec_interleaved(&mut self.pending);
                            if self.pending.is_empty() {
                                continue;
                            }
                            self.pending_index = 0;
                            return true;
                        }
                        Err(SymphoniaError::DecodeError(_)) => {
                            self.consecutive_errors = self.consecutive_errors.saturating_add(1);
                            if self.consecutive_errors >= 64 {
                                self.finished = true;
                                return false;
                            }
                        }
                        Err(SymphoniaError::ResetRequired) => {}
                        Err(_) => {
                            self.finished = true;
                            return false;
                        }
                    }
                }
                Ok(None) | Err(_) => {
                    self.finished = true;
                    return false;
                }
            }
        }
    }
}

fn seek_error(message: impl Into<String>) -> SeekError {
    let error: Arc<dyn std::error::Error + Send + Sync> =
        Arc::new(std::io::Error::other(message.into()));
    SeekError::Other(error)
}

impl Iterator for SymphoniaSource {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if self.pending_index < self.pending.len() {
                let sample = self.pending[self.pending_index];
                self.pending_index += 1;
                return Some(sample);
            }
            if !self.refill() {
                return None;
            }
        }
    }
}

impl Source for SymphoniaSource {
    fn current_span_len(&self) -> Option<usize> {
        if self.finished && self.pending_index >= self.pending.len() {
            Some(0)
        } else {
            Some(usize::from(self.channels.get()))
        }
    }

    fn channels(&self) -> ChannelCount {
        self.channels
    }

    fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        self.total_duration
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let Some(time) = Time::try_from_secs_f64(pos.as_secs_f64()) else {
            return Err(seek_error("invalid seek position"));
        };
        self.format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time,
                    track_id: Some(self.track_id),
                },
            )
            .map_err(|error| seek_error(format!("symphonia seek failed: {error}")))?;
        self.decoder.reset();
        self.pending.clear();
        self.pending_index = 0;
        self.finished = false;
        self.consecutive_errors = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_fallback_source_decodes_and_seeks() {
        // Generate a tiny in-memory WAV to exercise PCM/RIFF through Symphonia.
        let dir = tempfile::tempdir().expect("tempdir");
        let wav_path = dir.path().join("tone.wav");
        let sample_rate = 8_000_u32;
        let frames = 1_600_u32;
        let data_len = frames * 2;
        let mut wav = Vec::with_capacity(44 + data_len as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&sample_rate.to_le_bytes());
        wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        wav.extend_from_slice(&2_u16.to_le_bytes());
        wav.extend_from_slice(&16_u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for frame in 0..frames {
            let sample = ((frame as f32 * 0.1).sin() * 8_000.0) as i16;
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        std::fs::write(&wav_path, wav).expect("write wav");
        let mut source = open(&wav_path).expect("open fallback source");
        assert_eq!(source.sample_rate().get(), sample_rate);
        assert_eq!(source.channels().get(), 1);
        let first: Vec<f32> = source.by_ref().take(100).collect();
        assert_eq!(first.len(), 100);
        assert!(first.iter().any(|sample| sample.abs() > 0.01));
        source.try_seek(Duration::from_millis(100)).expect("seek");
        let after: Vec<f32> = source.by_ref().take(100).collect();
        assert_eq!(after.len(), 100);
        assert!(after.iter().any(|sample| sample.abs() > 0.01));
    }
}
