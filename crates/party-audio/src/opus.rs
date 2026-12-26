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

/// Returns `true` when `path` starts with a WebM/Matroska or Ogg capture signature.
#[must_use]
pub fn has_opus_container_magic(path: &Path) -> bool {
    match read_container_magic(path).0 {
        Some(magic) => magic == EBML_MAGIC || magic == OGG_MAGIC,
        None => false,
    }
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
    scratch: Vec<f32>,
    pending: Vec<f32>,
    total_duration: Option<Duration>,
    eof: bool,
}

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
            scratch: vec![0.0; max_frames * channels],
            pending: Vec::with_capacity(MAX_OPUS_FRAME_FRAMES * channels),
            total_duration,
            eof: false,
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

    /// Decodes the next non-empty Opus packet, returning interleaved PCM samples.
    ///
    /// The returned slice is valid until the next call. `Ok(None)` marks the end of the stream.
    pub fn next_chunk(&mut self) -> Result<Option<&[f32]>, OpusDecodeError> {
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
                    Ok(frames) => frames,
                    Err(error) => {
                        return Err(OpusDecodeError::Corrupt(format!(
                            "Opus packet decode failed: {error}"
                        )));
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
