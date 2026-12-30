//! Pure-Rust WebM/Matroska and Ogg Opus decoding.
//!
//! YouTube's itag 251 audio is a WebM container carrying Opus packets. Symphonia 0.6.1 demuxes
//! WebM/Matroska and Ogg containers but ships no Opus decoder, so packets are handed to the pure
//! Rust RFC 8251 decoder in `opus-decoder`. No native library, no FFI and no external binary are
//! involved, which keeps the same pipeline usable on Android later.
//!
//! Output is always interleaved `f32` PCM at 48 kHz (Opus' native rate) with 1 or 2 channels.
//! `rodio`/cpal converts sample rate and channel count to the output device when the source is
//! attached to a mixer.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use opus_decoder::OpusDecoder;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use thiserror::Error;

/// Wrapper allowing any `Read + Seek + Send + Sync` reader (for example a growing-file reader)
/// to be probed and demuxed by Symphonia.
struct ReaderMediaSource<R> {
    inner: R,
    byte_len: Option<u64>,
    seekable: bool,
}

impl<R: Read + Seek + Send + Sync> Read for ReaderMediaSource<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.read(buf)
    }
}

impl<R: Read + Seek + Send + Sync> Seek for ReaderMediaSource<R> {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(pos)
    }
}

impl<R: Read + Seek + Send + Sync> MediaSource for ReaderMediaSource<R> {
    fn is_seekable(&self) -> bool {
        self.seekable
    }

    fn byte_len(&self) -> Option<u64> {
        self.byte_len
    }
}

/// Opus always decodes at 48 kHz; the decoder outputs this rate for every stream.
pub const OPUS_SAMPLE_RATE_HZ: u32 = 48_000;
/// Maximum decoded samples per channel in one Opus packet (120 ms at 48 kHz).
const MAX_OPUS_FRAME_FRAMES: usize = 5_760;
/// Matroska/WebM top-level EBML element id (`1A 45 DF A3`).
pub const EBML_MAGIC: [u8; 4] = [0x1A, 0x45, 0xDF, 0xA3];
/// Ogg page capture pattern (`OggS`).
pub const OGG_MAGIC: [u8; 4] = *b"OggS";

/// Errors returned while opening or decoding an Opus stream.
#[derive(Debug, Error)]
pub enum OpusDecodeError {
    /// Filesystem or stream I/O failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// The file is a valid container but does not carry a supported Opus stream (for example an
    /// Ogg Vorbis file or a WebM with a non-Opus audio track). Callers may fall back to another
    /// decoder for this case.
    #[error("not a supported Opus stream: {0}")]
    NotOpus(String),

    /// The container or an Opus packet is malformed.
    #[error("corrupt Opus stream: {0}")]
    Corrupt(String),

    /// A valid Opus feature that this decoder does not implement (for example multichannel
    /// mapping family 1).
    #[error("unsupported Opus stream: {0}")]
    Unsupported(String),

    /// A seek was cancelled because a newer seek or playback change superseded it.
    #[error("Opus seek cancelled")]
    Cancelled,
}

impl OpusDecodeError {
    /// Returns `true` when the input is not an Opus stream and a fallback decoder may be tried.
    #[must_use]
    pub fn is_not_opus(&self) -> bool {
        matches!(self, Self::NotOpus(_))
    }
}

/// Decoded interleaved PCM for a complete Opus file.
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedOpusPcm {
    /// Output sample rate in Hz (always [`OPUS_SAMPLE_RATE_HZ`]).
    pub sample_rate: u32,
    /// Number of interleaved channels (1 or 2).
    pub channels: u16,
    /// Interleaved `f32` samples in `-1.0..=1.0`.
    pub samples: Vec<f32>,
}

impl DecodedOpusPcm {
    /// Number of frames (samples per channel) in [`Self::samples`].
    #[must_use]
    pub fn frames(&self) -> usize {
        let channels = usize::from(self.channels);
        self.samples.len().checked_div(channels).unwrap_or(0)
    }

    /// Decoded duration in seconds.
    #[must_use]
    pub fn duration_secs(&self) -> f64 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.frames() as f64 / f64::from(self.sample_rate)
        }
    }

    /// Largest absolute sample value, useful for silence checks in tests.
    #[must_use]
    pub fn peak(&self) -> f32 {
        self.samples
            .iter()
            .fold(0.0_f32, |peak, sample| peak.max(sample.abs()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OpusHeadInfo {
    channels: usize,
    pre_skip: u32,
    input_sample_rate: u32,
    output_gain_q7_8: i16,
}

impl OpusHeadInfo {
    fn output_gain_linear(self) -> f32 {
        let gain_db = f32::from(self.output_gain_q7_8) / 256.0;
        if gain_db == 0.0 {
            1.0
        } else {
            10.0_f32.powf(gain_db / 20.0)
        }
    }
}

fn parse_opus_head(data: &[u8]) -> Result<OpusHeadInfo, OpusDecodeError> {
    if data.len() < 19 || &data[..8] != b"OpusHead" {
        return Err(OpusDecodeError::Corrupt(
            "missing or truncated RFC 7845 OpusHead".to_owned(),
        ));
    }
    let version = data[8];
    if version >> 4 != 0 {
        return Err(OpusDecodeError::Unsupported(format!(
            "OpusHead version {version} is not supported"
        )));
    }
    let channels = usize::from(data[9]);
    let pre_skip = u32::from(u16::from_le_bytes([data[10], data[11]]));
    let input_sample_rate = u32::from_le_bytes([data[12], data[13], data[14], data[15]]);
    let output_gain_q7_8 = i16::from_le_bytes([data[16], data[17]]);
    let mapping_family = data[18];
    if channels == 0 {
        return Err(OpusDecodeError::Corrupt(
            "OpusHead channel count is zero".to_owned(),
        ));
    }
    if mapping_family != 0 {
        return Err(OpusDecodeError::Unsupported(format!(
            "Opus channel mapping family {mapping_family} is not supported (only mono/stereo mapping family 0)"
        )));
    }
    if channels > 2 {
        return Err(OpusDecodeError::Unsupported(format!(
            "Opus channel mapping family 0 supports at most 2 channels, found {channels}"
        )));
    }
    Ok(OpusHeadInfo {
        channels,
        pre_skip,
        input_sample_rate,
        output_gain_q7_8,
    })
}

fn map_open_error(error: SymphoniaError) -> OpusDecodeError {
    match error {
        SymphoniaError::IoError(io) => OpusDecodeError::Io(io),
        SymphoniaError::Unsupported(message) => OpusDecodeError::NotOpus(message.to_owned()),
        SymphoniaError::DecodeError(message) => OpusDecodeError::Corrupt(message.to_owned()),
        SymphoniaError::LimitError(message) => OpusDecodeError::Corrupt(message.to_owned()),
        SymphoniaError::SeekError(kind) => {
            OpusDecodeError::Corrupt(format!("container seek error: {kind:?}"))
        }
        SymphoniaError::ResetRequired => {
            OpusDecodeError::Unsupported("chained Ogg streams are not supported".to_owned())
        }
        other => OpusDecodeError::Corrupt(other.to_string()),
    }
}

fn map_packet_error(error: SymphoniaError) -> OpusDecodeError {
    match error {
        SymphoniaError::IoError(io) => OpusDecodeError::Io(io),
        SymphoniaError::DecodeError(message) => OpusDecodeError::Corrupt(message.to_owned()),
        SymphoniaError::LimitError(message) => OpusDecodeError::Corrupt(message.to_owned()),
        SymphoniaError::Unsupported(message) => OpusDecodeError::Unsupported(message.to_owned()),
        SymphoniaError::SeekError(kind) => {
            OpusDecodeError::Corrupt(format!("container seek error: {kind:?}"))
        }
        SymphoniaError::ResetRequired => {
            OpusDecodeError::Unsupported("chained Ogg streams are not supported".to_owned())
        }
        other => OpusDecodeError::Corrupt(other.to_string()),
    }
}

fn media_duration(format: &dyn FormatReader) -> Option<Duration> {
    let info = format.media_info();
    let time_base = info.time_base?;
    let duration = info.duration?;
    let time = time_base.calc_duration(duration)?;
    let secs = time.as_secs_f64();
    if secs.is_finite() && secs > 0.0 {
        Duration::try_from_secs_f64(secs).ok()
    } else {
        None
    }
}

/// Inspects the first four bytes of `path` to recognise WebM/Ogg containers.
///
/// Returns `(magic, complete)` where `complete` is false only for files shorter than 4 bytes.
#[must_use]
pub fn read_container_magic(path: &Path) -> (Option<[u8; 4]>, bool) {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(_) => return (None, false),
    };
    let mut magic = [0_u8; 4];
    let mut filled = 0;
    while filled < magic.len() {
        match file.read(&mut magic[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(_) => return (None, false),
        }
    }
    if filled == magic.len() {
        (Some(magic), true)
    } else {
        (None, false)
    }
}

/// Probes the container duration of an Opus file without decoding audio.
///
/// WebM streams produced by YouTube often omit the container duration header; in that case this
/// scans packet timestamps only (cheap demuxing) instead of decoding every frame.
pub fn probe_opus_duration_secs(path: &Path) -> Result<Option<f64>, OpusDecodeError> {
    let mut decoder = OpusFileDecoder::open(path)?;
    if let Some(duration) = decoder.total_duration {
        return Ok(Some(duration.as_secs_f64()));
    }
    let track_id = decoder.track_id;
    let time_base = decoder.format.media_info().time_base.or_else(|| {
        decoder
            .format
            .tracks()
            .iter()
            .find(|track| track.id == track_id)
            .and_then(|track| track.time_base)
    });
    if let Some(time_base) = time_base {
        let mut end_secs = 0.0_f64;
        loop {
            match decoder.format.next_packet() {
                Ok(Some(packet)) => {
                    if packet.track_id != track_id {
                        continue;
                    }
                    let start = time_base
                        .calc_time(packet.pts)
                        .map(|time| time.as_secs_f64())
                        .unwrap_or(0.0);
                    let duration = time_base
                        .calc_duration(packet.dur)
                        .map(|time| time.as_secs_f64())
                        .unwrap_or(0.0);
                    if start + duration > end_secs {
                        end_secs = start + duration;
                    }
                }
                Ok(None) => break,
                Err(error) => return Err(map_packet_error(error)),
            }
        }
        if end_secs.is_finite() && end_secs > 0.0 {
            return Ok(Some(end_secs));
        }
    }
    // Containers without a time base still expose per-packet Opus TOC durations; sum them
    // without invoking the audio decoder so analysis can plan windows without a second pass.
    let mut total_frames = 0_u64;
    loop {
        match decoder.format.next_packet() {
            Ok(Some(packet)) => {
                if packet.track_id != track_id {
                    continue;
                }
                if let Some(frames) = opus_packet_duration_frames(packet.data.as_ref()) {
                    total_frames = total_frames.saturating_add(frames);
                }
            }
            Ok(None) => break,
            Err(error) => return Err(map_packet_error(error)),
        }
    }
    let frames = total_frames.saturating_sub(decoder.initial_pre_skip);
    if frames == 0 {
        return Ok(None);
    }
    let seconds = frames as f64 / f64::from(OPUS_SAMPLE_RATE_HZ);
    Ok((seconds.is_finite() && seconds > 0.0).then_some(seconds))
}

/// Decodes only the given time ranges (`[start_secs, end_secs)`) of an Opus stream, emitting mono
/// 48 kHz chunks with their absolute start timestamp. Packets outside all ranges are demuxed but
/// never decoded; the Opus decoder is reset between disjoint ranges. Returning `false` from
/// `on_chunk` stops decoding early (used for cooperative cancellation).
pub fn decode_opus_mono_ranges<F>(
    path: &Path,
    ranges: &[(f64, f64)],
    mut on_chunk: F,
) -> Result<(), OpusDecodeError>
where
    F: FnMut(f64, &[f32]) -> bool,
{
    if ranges.is_empty() {
        return Ok(());
    }
    let OpusFileDecoder {
        mut format,
        track_id,
        mut decoder,
        channels,
        output_gain,
        mut pre_skip_remaining,
        mut scratch,
        ..
    } = OpusFileDecoder::open(path)?;
    let time_base = format
        .media_info()
        .time_base
        .or_else(|| {
            format
                .tracks()
                .iter()
                .find(|track| track.id == track_id)
                .and_then(|track| track.time_base)
        })
        .ok_or_else(|| OpusDecodeError::Corrupt("container has no time base".to_owned()))?;
    let mut mono = Vec::with_capacity(MAX_OPUS_FRAME_FRAMES);
    let mut active_range: Option<usize> = None;
    let mut consecutive_packet_errors = 0_u32;
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(error) => return Err(map_packet_error(error)),
        };
        if packet.track_id != track_id || packet.data.is_empty() {
            continue;
        }
        let start_secs = time_base
            .calc_time(packet.pts)
            .map(|time| time.as_secs_f64())
            .unwrap_or(0.0);
        let duration_secs = time_base
            .calc_duration(packet.dur)
            .map(|time| time.as_secs_f64())
            .unwrap_or(0.02);
        let range_index = ranges
            .iter()
            .position(|(start, end)| start_secs < *end && start_secs + duration_secs > *start);
        let Some(range_index) = range_index else {
            if active_range.take().is_some() {
                decoder.reset();
            }
            continue;
        };
        if active_range != Some(range_index) {
            decoder.reset();
            active_range = Some(range_index);
        }
        let decoded_frames = match decoder.decode_float(packet.data.as_ref(), &mut scratch, false) {
            Ok(frames) => {
                consecutive_packet_errors = 0;
                frames
            }
            Err(_) => {
                consecutive_packet_errors = consecutive_packet_errors.saturating_add(1);
                if consecutive_packet_errors >= MAX_CONSECUTIVE_PACKET_ERRORS {
                    return Err(OpusDecodeError::Corrupt(
                        "Opus packet decode failed repeatedly".to_owned(),
                    ));
                }
                continue;
            }
        };
        if decoded_frames == 0 {
            continue;
        }
        let mut frames = decoded_frames.min(scratch.len() / channels);
        let mut start_frame = 0_usize;
        if pre_skip_remaining > 0 {
            let skip = (pre_skip_remaining as usize).min(frames);
            pre_skip_remaining -= skip as u64;
            start_frame = skip;
            frames -= skip;
        }
        if frames == 0 {
            continue;
        }
        let slice = &scratch[start_frame * channels..(start_frame + frames) * channels];
        mono.clear();
        if channels == 1 {
            mono.extend(slice.iter().map(|sample| sample * output_gain));
        } else {
            mono.extend(slice.chunks_exact(channels).map(|frame| {
                let sum: f32 = frame.iter().copied().sum();
                (sum / channels as f32) * output_gain
            }));
        }
        let chunk_start_secs = start_secs + start_frame as f64 / f64::from(OPUS_SAMPLE_RATE_HZ);
        if !on_chunk(chunk_start_secs, &mono) {
            return Ok(());
        }
    }
    Ok(())
}

/// Returns `true` when `path` starts with a WebM/Matroska or Ogg capture signature.
#[must_use]
pub fn has_opus_container_magic(path: &Path) -> bool {
    match read_container_magic(path).0 {
        Some(magic) => magic == EBML_MAGIC || magic == OGG_MAGIC,
        None => false,
    }
}

/// Returns the number of decoded 48 kHz frames carried by an Opus packet, derived from its TOC
/// byte without invoking the decoder. Returns `None` for malformed/empty packets.
fn opus_packet_duration_frames(packet: &[u8]) -> Option<u64> {
    let toc = *packet.first()?;
    let config = toc >> 3;
    let frame_frames: u64 = match config {
        0..=11 => match config & 3 {
            0 => 480,   // 10 ms
            1 => 960,   // 20 ms
            2 => 1_920, // 40 ms
            _ => 2_880, // 60 ms
        },
        12..=15 => {
            if config & 1 == 0 {
                480
            } else {
                960
            }
        }
        16..=31 => match config & 3 {
            0 => 120, // 2.5 ms
            1 => 240, // 5 ms
            2 => 480, // 10 ms
            _ => 960, // 20 ms
        },
        _ => return None,
    };
    let frame_count = match toc & 3 {
        0 => 1_u64,
        1 | 2 => 2,
        3 => u64::from(*packet.get(1)? & 0x3f),
        _ => unreachable!(),
    };
    if frame_count == 0 {
        return None;
    }
    let frames = frame_frames.saturating_mul(frame_count);
    (frames <= MAX_OPUS_FRAME_FRAMES as u64).then_some(frames)
}

/// Streaming Opus decoder for WebM/Matroska and Ogg files.
///
/// `next_chunk` returns one decoded Opus packet at a time as interleaved `f32` samples at
/// [`OPUS_SAMPLE_RATE_HZ`]. Encoder pre-skip is trimmed from the start and the OpusHead output
/// gain is applied. Trailing container discard padding is not exposed by the Symphonia MKV
/// demuxer, so at most a few milliseconds of trailing padding may remain.
pub struct OpusFileDecoder {
    format: Box<dyn FormatReader>,
    track_id: u32,
    decoder: OpusDecoder,
    channels: usize,
    original_sample_rate: Option<u32>,
    output_gain: f32,
    pre_skip_remaining: u64,
    initial_pre_skip: u64,
    scratch: Vec<f32>,
    pending: Vec<f32>,
    pending_ready: bool,
    total_duration: Option<Duration>,
    eof: bool,
    consecutive_packet_errors: u32,
}

/// Maximum consecutive corrupt Opus packets skipped before giving up on the stream.
const MAX_CONSECUTIVE_PACKET_ERRORS: u32 = 32;

impl OpusFileDecoder {
    /// Opens `path`, probes the container and validates that its audio track is mono/stereo Opus.
    ///
    /// Non-Opus containers/tracks return [`OpusDecodeError::NotOpus`] so callers can fall back to
    /// the regular decoder.
    pub fn open(path: &Path) -> Result<Self, OpusDecodeError> {
        let file = File::open(path)?;
        let byte_len = file.metadata().ok().map(|metadata| metadata.len());
        let extension = path.extension().and_then(|value| value.to_str());
        Self::open_media_source(
            Box::new(ReaderMediaSource {
                inner: file,
                byte_len,
                seekable: true,
            }),
            extension,
        )
    }

    /// Opens an Opus stream from an arbitrary seekable reader (for example a growing download
    /// file). `extension` is an optional container hint such as `"webm"` or `"ogg"`.
    pub fn open_reader<R>(
        reader: R,
        extension: Option<&str>,
        byte_len: Option<u64>,
    ) -> Result<Self, OpusDecodeError>
    where
        R: Read + Seek + Send + Sync + 'static,
    {
        Self::open_media_source(
            Box::new(ReaderMediaSource {
                inner: reader,
                byte_len,
                seekable: true,
            }),
            extension,
        )
    }

    fn open_media_source(
        source: Box<dyn MediaSource>,
        extension: Option<&str>,
    ) -> Result<Self, OpusDecodeError> {
        let mss = MediaSourceStream::new(source, Default::default());
        let mut hint = Hint::new();
        if let Some(extension) = extension {
            hint.with_extension(extension);
        }
        let format = symphonia::default::get_probe()
            .probe(
                &hint,
                mss,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(map_open_error)?;

        let (track_id, codec_params, delay) = {
            let track = format
                .default_track(TrackType::Audio)
                .ok_or_else(|| OpusDecodeError::NotOpus("no audio track".to_owned()))?;
            let codec_params = track
                .codec_params
                .as_ref()
                .and_then(CodecParameters::audio)
                .cloned()
                .ok_or_else(|| {
                    OpusDecodeError::NotOpus("audio track has no codec parameters".to_owned())
                })?;
            (track.id, codec_params, track.delay)
        };

        if codec_params.codec != CODEC_ID_OPUS {
            return Err(OpusDecodeError::NotOpus(format!(
                "audio codec is not Opus (codec id {:?})",
                codec_params.codec
            )));
        }

        let head = match codec_params.extra_data.as_deref() {
            Some(data) if !data.is_empty() => Some(parse_opus_head(data)?),
            _ => None,
        };
        let channels = match head {
            Some(head) => head.channels,
            None => codec_params
                .channels
                .as_ref()
                .map(symphonia::core::audio::Channels::count)
                .unwrap_or(0),
        };
        if channels == 0 {
            return Err(OpusDecodeError::Corrupt(
                "Opus track has no channel count".to_owned(),
            ));
        }
        if channels > 2 {
            return Err(OpusDecodeError::Unsupported(format!(
                "only mono/stereo Opus output is supported, found {channels} channels"
            )));
        }

        let pre_skip_remaining = head
            .map(|head| u64::from(head.pre_skip))
            .or_else(|| delay.map(u64::from))
            .unwrap_or(0);
        let output_gain = head.map_or(1.0, OpusHeadInfo::output_gain_linear);
        let original_sample_rate = head
            .map(|head| head.input_sample_rate)
            .filter(|rate| *rate > 0);
        let decoder = OpusDecoder::new(OPUS_SAMPLE_RATE_HZ, channels)
            .map_err(|error| OpusDecodeError::Unsupported(format!("Opus decoder init: {error}")))?;
        let max_frames = decoder
            .max_frame_size_per_channel()
            .min(MAX_OPUS_FRAME_FRAMES);
        let total_duration = media_duration(format.as_ref());

        Ok(Self {
            format,
            track_id,
            decoder,
            channels,
            original_sample_rate,
            output_gain,
            pre_skip_remaining,
            initial_pre_skip: pre_skip_remaining,
            scratch: vec![0.0; max_frames * channels],
            pending: Vec::with_capacity(MAX_OPUS_FRAME_FRAMES * channels),
            pending_ready: false,
            total_duration,
            eof: false,
            consecutive_packet_errors: 0,
        })
    }

    /// Output sample rate in Hz (always [`OPUS_SAMPLE_RATE_HZ`]).
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        OPUS_SAMPLE_RATE_HZ
    }

    /// Number of output channels (1 or 2).
    #[must_use]
    pub fn channels(&self) -> u16 {
        self.channels as u16
    }

    /// Container-declared duration when available.
    #[must_use]
    pub fn total_duration(&self) -> Option<Duration> {
        self.total_duration
    }

    /// Original input sample rate advertised by the OpusHead, when available.
    ///
    /// Opus decoding always runs at 48 kHz; this value is informational (for example 48 000 from
    /// YouTube itag 251).
    #[must_use]
    pub fn original_sample_rate(&self) -> Option<u32> {
        self.original_sample_rate
    }

    /// Repositions this freshly-opened decoder to `target_secs` (output time after Opus pre-skip)
    /// without decoding every packet from the start of the file.
    ///
    /// The container is scanned by demuxing packets and computing their Opus frame durations from
    /// the TOC byte, then decoding starts up to 250 ms before the target so the stateful Opus
    /// decoder converges before the requested position. Must be called on a freshly opened
    /// decoder (before the first [`Self::next_chunk`] call). Positions past the end mark the
    /// decoder as exhausted, so the next call to [`Self::next_chunk`] returns `Ok(None)`.
    pub fn seek_to_secs(&mut self, target_secs: f64) -> Result<(), OpusDecodeError> {
        self.seek_to_secs_cancellable(target_secs, None)
    }

    /// Like [`Self::seek_to_secs`], cooperatively observing `cancel` while scanning packets.
    pub(crate) fn seek_to_secs_cancellable(
        &mut self,
        target_secs: f64,
        cancel: Option<&AtomicBool>,
    ) -> Result<(), OpusDecodeError> {
        const SEEK_PREROLL_FRAMES: u64 = 12_000; // 250 ms at 48 kHz
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(OpusDecodeError::Cancelled);
        }
        if !target_secs.is_finite() {
            return Err(OpusDecodeError::Corrupt(format!(
                "invalid seek position {target_secs}"
            )));
        }
        let target_frames = (target_secs.max(0.0) * f64::from(OPUS_SAMPLE_RATE_HZ))
            .round()
            .max(0.0) as u64;
        // Raw packet-clock position; output time 0 is `initial_pre_skip` raw frames in.
        let target_raw = target_frames.saturating_add(self.initial_pre_skip);
        let start_raw = target_raw.saturating_sub(SEEK_PREROLL_FRAMES);
        self.decoder.reset();
        self.pending.clear();
        self.pending_ready = false;
        self.eof = false;
        self.pre_skip_remaining = 0;
        self.consecutive_packet_errors = 0;
        let channels = self.channels.max(1);
        let mut raw_cursor = 0_u64;
        let mut packets_since_cancel_check = 0_u32;
        loop {
            if let Some(cancel) = cancel {
                packets_since_cancel_check = packets_since_cancel_check.saturating_add(1);
                if packets_since_cancel_check >= 64 {
                    packets_since_cancel_check = 0;
                    if cancel.load(Ordering::Relaxed) {
                        return Err(OpusDecodeError::Cancelled);
                    }
                }
            }
            let packet = match self.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => {
                    self.eof = true;
                    return Ok(());
                }
                Err(error) => return Err(map_packet_error(error)),
            };
            if packet.track_id != self.track_id || packet.data.is_empty() {
                continue;
            }
            if raw_cursor < start_raw {
                let estimated = opus_packet_duration_frames(packet.data.as_ref()).unwrap_or(960);
                if raw_cursor.saturating_add(estimated) <= start_raw {
                    raw_cursor = raw_cursor.saturating_add(estimated);
                    continue;
                }
            }
            let decoded_frames =
                match self
                    .decoder
                    .decode_float(packet.data.as_ref(), &mut self.scratch, false)
                {
                    Ok(frames) => {
                        self.consecutive_packet_errors = 0;
                        frames
                    }
                    Err(_) => {
                        self.consecutive_packet_errors =
                            self.consecutive_packet_errors.saturating_add(1);
                        if self.consecutive_packet_errors >= MAX_CONSECUTIVE_PACKET_ERRORS {
                            return Err(OpusDecodeError::Corrupt(
                                "Opus packet decode failed repeatedly".to_owned(),
                            ));
                        }
                        continue;
                    }
                };
            let frames = decoded_frames.min(self.scratch.len() / channels);
            if frames == 0 {
                continue;
            }
            let packet_end = raw_cursor.saturating_add(frames as u64);
            if packet_end <= target_raw {
                raw_cursor = packet_end;
                continue;
            }
            let skip_frames = target_raw.saturating_sub(raw_cursor) as usize;
            if skip_frames >= frames {
                raw_cursor = packet_end;
                continue;
            }
            let start = skip_frames * channels;
            let end = frames * channels;
            if self.output_gain == 1.0 {
                self.pending.extend_from_slice(&self.scratch[start..end]);
            } else {
                self.pending.extend(
                    self.scratch[start..end]
                        .iter()
                        .map(|sample| sample * self.output_gain),
                );
            }
            self.pending_ready = true;
            return Ok(());
        }
    }

    /// Decodes the next non-empty Opus packet, returning interleaved PCM samples.
    ///
    /// The returned slice is valid until the next call. `Ok(None)` marks the end of the stream.
    pub fn next_chunk(&mut self) -> Result<Option<&[f32]>, OpusDecodeError> {
        if self.pending_ready {
            self.pending_ready = false;
            return Ok(Some(self.pending.as_slice()));
        }
        self.pending.clear();
        loop {
            if self.eof {
                return Ok(None);
            }
            let packet = match self.format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => {
                    self.eof = true;
                    return Ok(None);
                }
                Err(error) => {
                    self.eof = true;
                    return Err(map_packet_error(error));
                }
            };
            if packet.track_id != self.track_id || packet.data.is_empty() {
                continue;
            }
            let decoded_frames =
                match self
                    .decoder
                    .decode_float(packet.data.as_ref(), &mut self.scratch, false)
                {
                    Ok(frames) => {
                        self.consecutive_packet_errors = 0;
                        frames
                    }
                    Err(error) => {
                        // Streaming containers occasionally carry a damaged packet; skip a
                        // bounded run of bad packets instead of cutting the whole track.
                        self.consecutive_packet_errors =
                            self.consecutive_packet_errors.saturating_add(1);
                        if self.consecutive_packet_errors >= MAX_CONSECUTIVE_PACKET_ERRORS {
                            return Err(OpusDecodeError::Corrupt(format!(
                                "Opus packet decode failed: {error}"
                            )));
                        }
                        continue;
                    }
                };
            if decoded_frames == 0 {
                continue;
            }
            let mut frames = decoded_frames.min(self.scratch.len() / self.channels);
            let mut start_frame = 0;
            if self.pre_skip_remaining > 0 {
                let skip = (self.pre_skip_remaining as usize).min(frames);
                self.pre_skip_remaining -= skip as u64;
                start_frame = skip;
                frames -= skip;
            }
            if frames == 0 {
                continue;
            }
            let start = start_frame * self.channels;
            let end = start + frames * self.channels;
            if self.output_gain == 1.0 {
                self.pending.extend_from_slice(&self.scratch[start..end]);
            } else {
                self.pending.extend(
                    self.scratch[start..end]
                        .iter()
                        .map(|sample| sample * self.output_gain),
                );
            }
            return Ok(Some(self.pending.as_slice()));
        }
    }

    /// Returns the chunk most recently returned by [`Self::next_chunk`] (empty before the first
    /// call or after end-of-stream).
    #[must_use]
    pub fn current_chunk(&self) -> &[f32] {
        self.pending.as_slice()
    }

    /// Decodes the rest of the stream into one interleaved buffer.
    pub fn decode_all(&mut self) -> Result<DecodedOpusPcm, OpusDecodeError> {
        let mut samples = Vec::new();
        while let Some(chunk) = self.next_chunk()? {
            samples.extend_from_slice(chunk);
        }
        Ok(DecodedOpusPcm {
            sample_rate: OPUS_SAMPLE_RATE_HZ,
            channels: self.channels as u16,
            samples,
        })
    }
}

/// Convenience helper: opens and fully decodes an Opus WebM/Ogg file into PCM.
pub fn decode_opus_file(path: &Path) -> Result<DecodedOpusPcm, OpusDecodeError> {
    let mut decoder = OpusFileDecoder::open(path)?;
    decoder.decode_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const FIXTURE_WEBM: &[u8] = include_bytes!("../tests/fixtures/opus_stereo_tone.webm");
    const FIXTURE_OGG: &[u8] = include_bytes!("../tests/fixtures/opus_mono_tone.opus");

    fn write_temp(name: &str, bytes: &[u8]) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(name);
        let mut file = File::create(&path).expect("create fixture");
        file.write_all(bytes).expect("write fixture");
        (dir, path)
    }

    #[test]
    fn parses_valid_opus_head() {
        let head = [
            b'O', b'p', b'u', b's', b'H', b'e', b'a', b'd', 1, 2, 0xB8, 0x01, 0x80, 0xBB, 0x00,
            0x00, 0x00, 0x00, 0,
        ];
        let parsed = parse_opus_head(&head).expect("valid head");
        assert_eq!(parsed.channels, 2);
        assert_eq!(parsed.pre_skip, 440);
        assert_eq!(parsed.input_sample_rate, 48_000);
        assert!((parsed.output_gain_linear() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn rejects_malformed_or_multichannel_opus_head() {
        assert!(matches!(
            parse_opus_head(b"not opus"),
            Err(OpusDecodeError::Corrupt(_))
        ));
        let mut head = [0_u8; 19];
        head[..8].copy_from_slice(b"OpusHead");
        head[8] = 1;
        head[9] = 2;
        head[18] = 1;
        assert!(matches!(
            parse_opus_head(&head),
            Err(OpusDecodeError::Unsupported(_))
        ));
        head[18] = 0;
        head[9] = 6;
        assert!(matches!(
            parse_opus_head(&head),
            Err(OpusDecodeError::Unsupported(_))
        ));
        head[9] = 0;
        assert!(matches!(
            parse_opus_head(&head),
            Err(OpusDecodeError::Corrupt(_))
        ));
    }

    #[test]
    fn probes_duration_and_decodes_only_requested_ranges() {
        let (_dir, path) = write_temp("range.webm", FIXTURE_WEBM);
        let duration = probe_opus_duration_secs(&path)
            .expect("probe duration")
            .expect("duration present");
        assert!((0.45..=0.55).contains(&duration), "duration={duration}");
        let mut starts = Vec::new();
        let mut frames = 0_usize;
        decode_opus_mono_ranges(&path, &[(0.0, 0.2)], |start, chunk| {
            starts.push(start);
            frames += chunk.len();
            true
        })
        .expect("decode range");
        assert!(frames > 0);
        assert!(
            starts.iter().all(|start| *start < 0.25),
            "only samples from the requested range should be emitted: {starts:?}"
        );
        let mut stopped_frames = 0_usize;
        decode_opus_mono_ranges(&path, &[(0.0, 0.5)], |_, chunk| {
            stopped_frames += chunk.len();
            false
        })
        .expect("early stop");
        assert!(stopped_frames > 0);
        assert!(stopped_frames <= frames.max(480));
    }

    #[test]
    fn decodes_webm_opus_fixture_to_stereo_pcm() {
        let decoded = decode_opus_file_from_bytes("fixture.webm", FIXTURE_WEBM);
        let decoded = decoded.expect("decode webm fixture");
        assert_eq!(decoded.sample_rate, OPUS_SAMPLE_RATE_HZ);
        assert_eq!(decoded.channels, 2);
        assert_eq!(decoded.samples.len() % 2, 0);
        assert!(decoded.frames() > 0);
        assert!(decoded.samples.iter().all(|sample| sample.is_finite()));
        assert!(
            decoded.peak() > 0.05,
            "fixture should contain audible audio"
        );
        let duration = decoded.duration_secs();
        assert!(
            (0.45..=0.55).contains(&duration),
            "expected ~0.5s of audio, got {duration}s"
        );
    }

    #[test]
    fn decodes_ogg_opus_fixture_to_mono_pcm() {
        let decoded =
            decode_opus_file_from_bytes("fixture.opus", FIXTURE_OGG).expect("decode ogg fixture");
        assert_eq!(decoded.sample_rate, OPUS_SAMPLE_RATE_HZ);
        assert_eq!(decoded.channels, 1);
        assert!(decoded.frames() > 0);
        assert!(decoded.peak() > 0.05);
        let duration = decoded.duration_secs();
        assert!(
            (0.20..=0.30).contains(&duration),
            "expected ~0.25s of audio, got {duration}s"
        );
    }

    fn decode_opus_file_from_bytes(
        name: &str,
        bytes: &[u8],
    ) -> Result<DecodedOpusPcm, OpusDecodeError> {
        let (_dir, path) = write_temp(name, bytes);
        decode_opus_file(&path)
    }

    #[test]
    fn open_reader_decodes_streaming_webm_bytes() {
        let reader = std::io::Cursor::new(FIXTURE_WEBM.to_vec());
        let mut decoder =
            OpusFileDecoder::open_reader(reader, Some("webm"), Some(FIXTURE_WEBM.len() as u64))
                .expect("open reader");
        let decoded = decoder.decode_all().expect("decode reader");
        assert_eq!(decoded.channels, 2);
        assert!(decoded.frames() > 0);
        assert!(decoded.peak() > 0.05);
    }

    #[test]
    fn missing_and_garbage_files_return_clear_errors() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("missing.webm");
        assert!(matches!(
            decode_opus_file(&missing),
            Err(OpusDecodeError::Io(_))
        ));

        let (_dir, garbage) = write_temp("garbage.webm", b"this is not a webm or opus file");
        let error = decode_opus_file(&garbage).expect_err("garbage must fail");
        assert!(
            matches!(
                error,
                OpusDecodeError::NotOpus(_) | OpusDecodeError::Corrupt(_)
            ),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn truncated_webm_fixture_returns_error_without_panicking() {
        let truncated = &FIXTURE_WEBM[..FIXTURE_WEBM.len().min(256)];
        let result =
            std::panic::catch_unwind(|| decode_opus_file_from_bytes("trunc.webm", truncated));
        assert!(result.is_ok(), "truncated stream must not panic");
        assert!(result.expect("no panic").is_err());
    }

    #[test]
    fn fast_seek_lands_on_requested_output_frame_with_preroll() {
        let (_dir, path) = write_temp("seek.webm", FIXTURE_WEBM);
        let bulk = decode_opus_file(&path).expect("bulk decode");
        let bulk_frames = bulk.frames();
        let target_frames = 19_200_u64; // 0.4 s, beyond the 250 ms preroll window
        let mut decoder = OpusFileDecoder::open(&path).expect("open");
        decoder
            .seek_to_secs(target_frames as f64 / f64::from(OPUS_SAMPLE_RATE_HZ))
            .expect("fast seek");
        let mut samples = Vec::new();
        while let Some(chunk) = decoder.next_chunk().expect("decode after seek") {
            samples.extend_from_slice(chunk);
        }
        let channels = usize::from(decoder.channels());
        let frames = samples.len() / channels;
        let expected_frames = bulk_frames - target_frames as usize;
        assert!(
            frames.abs_diff(expected_frames) <= 2,
            "seeked {frames} frames, expected ~{expected_frames}"
        );
        let bulk_offset = target_frames as usize * channels;
        let comparable =
            (samples.len().min(bulk.samples.len() - bulk_offset)).min(4_000 * channels);
        assert!(comparable > 0);
        let max_diff = samples[..comparable]
            .iter()
            .zip(bulk.samples[bulk_offset..bulk_offset + comparable].iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff < 0.05,
            "fast seek output diverged from full decode: max diff {max_diff}"
        );
    }

    #[test]
    fn fast_seek_honours_pre_cancelled_token_and_end_of_stream() {
        let (_dir, path) = write_temp("seek-cancel.webm", FIXTURE_WEBM);
        let mut decoder = OpusFileDecoder::open(&path).expect("open");
        let cancel = AtomicBool::new(true);
        assert!(matches!(
            decoder.seek_to_secs_cancellable(0.2, Some(&cancel)),
            Err(OpusDecodeError::Cancelled)
        ));

        let (_dir2, path2) = write_temp("seek-eof.webm", FIXTURE_WEBM);
        let mut decoder = OpusFileDecoder::open(&path2).expect("open");
        decoder.seek_to_secs(10.0).expect("past end seek");
        assert!(decoder.next_chunk().expect("read past end").is_none());
    }

    #[test]
    fn opus_packet_duration_parser_covers_toc_configurations() {
        // 20 ms CELT fullband single frame: config 31 (<<3 = 0xF8) code 0.
        assert_eq!(opus_packet_duration_frames(&[0xF8]), Some(960));
        // 60 ms SILK narrowband single frame: config 3 (<<3 = 0x18) code 0.
        assert_eq!(opus_packet_duration_frames(&[0x18]), Some(2_880));
        // 10 ms Hybrid super-wideband, code 1 => two 10 ms frames.
        assert_eq!(opus_packet_duration_frames(&[0x61]), Some(960));
        // 2.5 ms CELT code 3 with 3 frames (byte 1 low 6 bits).
        assert_eq!(opus_packet_duration_frames(&[0x83, 0x03]), Some(360));
        // Zero frame count is invalid.
        assert_eq!(opus_packet_duration_frames(&[0x83, 0x00]), None);
    }

    #[test]
    #[ignore = "requires PARTY_OPUS_SEEK_FIXTURE pointing to a long WebM/Opus file"]
    fn long_opus_seek_is_fast_and_matches_neighbor_window() {
        let path = std::env::var("PARTY_OPUS_SEEK_FIXTURE")
            .map(std::path::PathBuf::from)
            .expect("set PARTY_OPUS_SEEK_FIXTURE");
        fn collect_frames(
            decoder: &mut OpusFileDecoder,
            skip_frames: usize,
            take_frames: usize,
        ) -> Vec<f32> {
            let channels = usize::from(decoder.channels());
            let mut skipped = 0_usize;
            let mut out = Vec::with_capacity(take_frames * channels);
            let mut taken = 0_usize;
            while taken < take_frames {
                let chunk = decoder
                    .next_chunk()
                    .expect("decode chunk")
                    .expect("unexpected end of stream");
                let mut pos = 0_usize;
                let mut frames = chunk.len() / channels;
                if skipped < skip_frames {
                    let skip = (skip_frames - skipped).min(frames);
                    skipped += skip;
                    pos += skip * channels;
                    frames -= skip;
                }
                if frames == 0 {
                    continue;
                }
                let take = (take_frames - taken).min(frames);
                out.extend_from_slice(&chunk[pos..pos + take * channels]);
                taken += take;
            }
            out
        }

        let mut decoder = OpusFileDecoder::open(&path).expect("open long fixture");
        let started = std::time::Instant::now();
        decoder.seek_to_secs(150.0).expect("seek to 150s");
        let direct = collect_frames(&mut decoder, 0, 4_800);
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs(2),
            "fast Opus seek took {elapsed:?} (expected < 2s)"
        );
        assert!(direct.iter().any(|sample| sample.abs() > 1e-4));

        let mut neighbor = OpusFileDecoder::open(&path).expect("open long fixture");
        neighbor.seek_to_secs(149.9).expect("seek to 149.9s");
        let neighbor_window = collect_frames(&mut neighbor, 4_800, 4_800);
        assert_eq!(direct.len(), neighbor_window.len());
        let max_diff = direct
            .iter()
            .zip(neighbor_window.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        let peak = direct
            .iter()
            .map(|sample| sample.abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff <= (peak * 0.35).max(0.03),
            "neighbor windows diverged: max_diff={max_diff}, peak={peak}"
        );
    }

    #[test]
    fn container_magic_helpers_recognise_fixtures() {
        let (_dir, webm) = write_temp("magic.webm", FIXTURE_WEBM);
        let (_dir2, ogg) = write_temp("magic.opus", FIXTURE_OGG);
        let (_dir3, text) = write_temp("magic.txt", b"hello world");
        assert_eq!(read_container_magic(&webm).0, Some(EBML_MAGIC));
        assert_eq!(read_container_magic(&ogg).0, Some(OGG_MAGIC));
        assert!(has_opus_container_magic(&webm));
        assert!(has_opus_container_magic(&ogg));
        assert!(!has_opus_container_magic(&text));
        assert!(!has_opus_container_magic(Path::new("/nonexistent/file")));
    }
}
