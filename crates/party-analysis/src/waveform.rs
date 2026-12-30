//! Compact versioned waveform BLOB codec for SQLite storage.
//!
//! Layout (little endian):
//! `[version: u8 = 1][bins: u16][duration_ms: u32][reserved: u8 = 0][bins peaks: u8]`.
//! The total length is exactly `8 + bins` bytes (136 bytes at the default 128 bins). Peaks are
//! normalized `0.0..=1.0` values quantized with `round(clamp(0..1) * 255)`. Silent all-zero
//! waveforms, wrong versions/lengths, non-finite durations and non-zero reserved bytes are
//! rejected.

use party_audio::WaveformAnalysis;

/// Current waveform BLOB format version.
pub const WAVEFORM_BLOB_VERSION: u8 = 1;
/// Fixed header size in bytes (version + bins + duration_ms + reserved).
pub const WAVEFORM_BLOB_HEADER_BYTES: usize = 8;
/// Minimum accepted waveform bucket count.
pub const WAVEFORM_MIN_BINS: u16 = 16;
/// Maximum accepted waveform bucket count.
pub const WAVEFORM_MAX_BINS: u16 = 512;
/// Default waveform bucket count stored by analysis/playback.
pub const WAVEFORM_DEFAULT_BINS: u16 = 128;

/// Decoded waveform BLOB with normalized peaks and millisecond duration.
#[derive(Clone, Debug, PartialEq)]
pub struct WaveformBlob {
    /// Format version (`WAVEFORM_BLOB_VERSION`).
    pub version: u8,
    /// Number of waveform buckets (`16..=512`).
    pub bins: u16,
    /// Duration encoded in the header in milliseconds.
    pub duration_ms: u32,
    /// Duration in seconds derived from `duration_ms`.
    pub duration_secs: f64,
    /// Normalized peaks reconstructed from the quantized bytes (`0.0..=1.0`).
    pub peaks: Vec<f32>,
}

/// Alias for callers that prefer an explicit decoded name.
pub type DecodedWaveform = WaveformBlob;

impl WaveformBlob {
    /// Converts the decoded BLOB into the playback-facing waveform shape.
    #[must_use]
    pub fn to_analysis(&self) -> WaveformAnalysis {
        WaveformAnalysis {
            peaks: self.peaks.clone(),
            duration_secs: self.duration_secs,
        }
    }
}

/// Validates waveform peaks using the same rule as the Master waveform path: bounded bucket
/// count, all finite and at least one non-zero peak.
#[must_use]
pub fn valid_waveform_peaks(peaks: &[f32]) -> bool {
    (usize::from(WAVEFORM_MIN_BINS)..=usize::from(WAVEFORM_MAX_BINS)).contains(&peaks.len())
        && peaks.iter().all(|peak| peak.is_finite())
        && peaks.iter().any(|peak| *peak > 0.0)
}

/// Encodes normalized peaks and duration into the compact versioned waveform BLOB.
///
/// # Errors
/// Returns a concise message when the bucket count is outside `16..=512`, the duration is not
/// finite/positive/representable in milliseconds, a peak is non-finite, or all peaks quantize to
/// zero (silent invalid waveform).
pub fn encode_waveform_blob(peaks: &[f32], duration_secs: f64) -> Result<Vec<u8>, String> {
    if !(usize::from(WAVEFORM_MIN_BINS)..=usize::from(WAVEFORM_MAX_BINS)).contains(&peaks.len()) {
        return Err(format!(
            "waveform bins must be in {}..={}, got {}",
            WAVEFORM_MIN_BINS,
            WAVEFORM_MAX_BINS,
            peaks.len()
        ));
    }
    if !duration_secs.is_finite() || duration_secs <= 0.0 {
        return Err("waveform duration must be finite and positive".to_owned());
    }
    let duration_ms_f64 = (duration_secs * 1000.0).round();
    if !duration_ms_f64.is_finite() || duration_ms_f64 > f64::from(u32::MAX) {
        return Err("waveform duration is out of range".to_owned());
    }
    let duration_ms = duration_ms_f64.max(1.0) as u32;
    let mut quantized = Vec::with_capacity(peaks.len());
    let mut any_non_zero = false;
    for &peak in peaks {
        if !peak.is_finite() {
            return Err("waveform peaks must be finite".to_owned());
        }
        let value = (peak.clamp(0.0, 1.0) * 255.0).round() as u8;
        any_non_zero |= value > 0;
        quantized.push(value);
    }
    if !any_non_zero {
        return Err("waveform is silent (all peaks quantize to zero)".to_owned());
    }
    let bins = u16::try_from(peaks.len()).map_err(|_| "waveform bins overflow".to_owned())?;
    let mut blob = Vec::with_capacity(WAVEFORM_BLOB_HEADER_BYTES + quantized.len());
    blob.push(WAVEFORM_BLOB_VERSION);
    blob.extend_from_slice(&bins.to_le_bytes());
    blob.extend_from_slice(&duration_ms.to_le_bytes());
    // Reserved byte keeps the header 8-byte aligned and the BLOB exactly `8 + bins` bytes.
    blob.push(0);
    blob.extend_from_slice(&quantized);
    Ok(blob)
}

/// Decodes and validates a waveform BLOB.
///
/// Rejects wrong versions, lengths not exactly `8 + bins`, out-of-range bins, zero/non-finite
/// durations, non-zero reserved bytes and silent all-zero waveforms.
#[must_use]
pub fn decode_waveform_blob(blob: &[u8]) -> Option<WaveformBlob> {
    if blob.len() < WAVEFORM_BLOB_HEADER_BYTES {
        return None;
    }
    let version = blob[0];
    if version != WAVEFORM_BLOB_VERSION {
        return None;
    }
    let bins = u16::from_le_bytes([blob[1], blob[2]]);
    if !(WAVEFORM_MIN_BINS..=WAVEFORM_MAX_BINS).contains(&bins) {
        return None;
    }
    if blob.len() != WAVEFORM_BLOB_HEADER_BYTES + usize::from(bins) {
        return None;
    }
    let duration_ms = u32::from_le_bytes([blob[3], blob[4], blob[5], blob[6]]);
    if duration_ms == 0 {
        return None;
    }
    if blob[7] != 0 {
        return None;
    }
    let peak_bytes = &blob[WAVEFORM_BLOB_HEADER_BYTES..];
    if !peak_bytes.iter().any(|byte| *byte > 0) {
        return None;
    }
    let peaks: Vec<f32> = peak_bytes
        .iter()
        .map(|byte| f32::from(*byte) / 255.0)
        .collect();
    Some(WaveformBlob {
        version,
        bins,
        duration_ms,
        duration_secs: f64::from(duration_ms) / 1000.0,
        peaks,
    })
}

/// Decodes a waveform BLOB while rejecting stale rows whose stored file size no longer matches
/// the current audio file metadata.
#[must_use]
pub fn decode_waveform_blob_for_file_size(
    blob: &[u8],
    stored_file_size: u64,
    current_file_size: u64,
) -> Option<WaveformBlob> {
    if stored_file_size == 0 || stored_file_size != current_file_size {
        return None;
    }
    decode_waveform_blob(blob)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_peaks(bins: usize) -> Vec<f32> {
        (0..bins)
            .map(|index| ((index as f32 * 0.37).sin().abs()).clamp(0.0, 1.0))
            .collect()
    }

    #[test]
    fn default_blob_is_exactly_136_bytes_and_roundtrips_quantized_peaks() {
        let peaks = sample_peaks(usize::from(WAVEFORM_DEFAULT_BINS));
        let blob = encode_waveform_blob(&peaks, 180.0).expect("encode");
        assert_eq!(blob.len(), 136);
        assert_eq!(blob.len(), usize::from(WAVEFORM_DEFAULT_BINS) + 8);
        assert_eq!(blob[0], WAVEFORM_BLOB_VERSION);
        assert_eq!(u16::from_le_bytes([blob[1], blob[2]]), 128);
        assert_eq!(
            u32::from_le_bytes([blob[3], blob[4], blob[5], blob[6]]),
            180_000
        );
        assert_eq!(blob[7], 0);

        let decoded = decode_waveform_blob(&blob).expect("decode");
        assert_eq!(decoded.version, 1);
        assert_eq!(decoded.bins, 128);
        assert_eq!(decoded.duration_ms, 180_000);
        assert_eq!(decoded.duration_secs, 180.0);
        assert_eq!(decoded.peaks.len(), 128);
        for (original, decoded) in peaks.iter().zip(decoded.peaks.iter()) {
            let expected = (original.clamp(0.0, 1.0) * 255.0).round() / 255.0;
            assert!((decoded - expected).abs() <= 1e-6);
        }
        assert_eq!(encode_waveform_blob(&peaks, 180.0), Ok(blob.clone()));
        assert_eq!(decode_waveform_blob(&blob), Some(decoded.clone()));
        assert_eq!(decoded.to_analysis().peaks, decoded.peaks);
    }

    #[test]
    fn accepts_bin_bounds_and_clamps_peak_outliers() {
        for bins in [
            usize::from(WAVEFORM_MIN_BINS),
            usize::from(WAVEFORM_MAX_BINS),
        ] {
            let mut peaks = sample_peaks(bins);
            peaks[0] = 4.0;
            peaks[1] = -2.0;
            let blob = encode_waveform_blob(&peaks, 12.5).expect("encode bounds");
            assert_eq!(blob.len(), 8 + bins);
            let decoded = decode_waveform_blob(&blob).expect("decode bounds");
            assert_eq!(decoded.peaks.len(), bins);
            assert_eq!(decoded.peaks[0], 1.0);
            assert_eq!(decoded.peaks[1], 0.0);
            assert_eq!(decoded.duration_ms, 12_500);
        }
    }

    #[test]
    fn rejects_invalid_encode_inputs() {
        let peaks = sample_peaks(16);
        assert!(encode_waveform_blob(&sample_peaks(15), 1.0).is_err());
        assert!(encode_waveform_blob(&sample_peaks(513), 1.0).is_err());
        for duration in [0.0, -1.0, f64::NAN, f64::INFINITY, 1.0e12] {
            assert!(
                encode_waveform_blob(&peaks, duration).is_err(),
                "duration {duration} must be rejected"
            );
        }
        assert!(encode_waveform_blob(&[0.0; 16], 1.0).is_err());
        let mut non_finite = peaks.clone();
        non_finite[3] = f32::NAN;
        assert!(encode_waveform_blob(&non_finite, 1.0).is_err());
    }

    #[test]
    fn rejects_corrupt_truncated_wrong_version_and_stale_blobs() {
        let peaks = sample_peaks(32);
        let blob = encode_waveform_blob(&peaks, 30.0).expect("encode");
        assert!(decode_waveform_blob(&[]).is_none());
        assert!(decode_waveform_blob(&blob[..4]).is_none());
        assert!(decode_waveform_blob(&blob[..blob.len() - 1]).is_none());
        let mut extra = blob.clone();
        extra.push(0);
        assert!(decode_waveform_blob(&extra).is_none());

        let mut wrong_version = blob.clone();
        wrong_version[0] = 2;
        assert!(decode_waveform_blob(&wrong_version).is_none());

        let mut wrong_bins = blob.clone();
        wrong_bins[1..3].copy_from_slice(&15_u16.to_le_bytes());
        assert!(decode_waveform_blob(&wrong_bins).is_none());

        let mut zero_duration = blob.clone();
        zero_duration[3..7].copy_from_slice(&0_u32.to_le_bytes());
        assert!(decode_waveform_blob(&zero_duration).is_none());

        let mut reserved = blob.clone();
        reserved[7] = 1;
        assert!(decode_waveform_blob(&reserved).is_none());

        let mut silent = blob.clone();
        for byte in &mut silent[8..] {
            *byte = 0;
        }
        assert!(decode_waveform_blob(&silent).is_none());

        assert!(decode_waveform_blob_for_file_size(&blob, 4096, 4096).is_some());
        assert!(decode_waveform_blob_for_file_size(&blob, 4096, 4097).is_none());
        assert!(decode_waveform_blob_for_file_size(&blob, 0, 0).is_none());
    }

    #[test]
    fn valid_waveform_peaks_matches_existing_rules() {
        assert!(valid_waveform_peaks(&sample_peaks(128)));
        assert!(!valid_waveform_peaks(&[0.0; 128]));
        assert!(!valid_waveform_peaks(&sample_peaks(15)));
        assert!(!valid_waveform_peaks(&sample_peaks(513)));
        let mut nan = sample_peaks(16);
        nan[0] = f32::NAN;
        assert!(!valid_waveform_peaks(&nan));
    }
}
