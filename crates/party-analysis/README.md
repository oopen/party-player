# party-analysis

Local music-analysis pipeline for party-player:

- **Beat This!** (ONNX, small model) via pure-Rust `rten`: beats, downbeats, BPM and grid confidence.
  Code and weights are MIT-licensed by CPJKU/JKU Linz; the authors note some training files have
  copyright/limited-CC terms.
  Models: `danigb/beat-this-rs` (`models/beat_this_small.onnx`, `models/mel_spectrogram.onnx`),
  checksum-verified on download.
- **PANNs MobileNetV2 AudioSet** (ONNX) via `rten`: AudioSet probabilities/tags and style features.
  PANNs weights are CC BY 4.0 (Kong et al., 2020); the ONNX conversion is from
  `minhducjp/webdonhac-models` (`panns_mnv2.onnx`). AudioSet ontology labels are CC BY-SA 4.0
  (`assets/audioset_labels.txt` derived from the public `class_labels_indices.csv`).
- **Audio decoding**: WebM/Ogg Opus (YouTube) is decoded in bounded chunks with `party-audio`'s
  pure-Rust Opus decoder and resampled with `rubato` to 32 kHz / 22.05 kHz; MP3/AAC/M4A falls back
  to Symphonia via `beat-this`. Each file is decoded once per analysis.
- **DSP fallback** in pure Rust: energy, low-band ratio, brightness and onset-autocorrelation BPM.
- **ReccoBeats** keyless catalogue enrichment (enabled by default in Master; cached; circuit-breaker;
  no audio uploads).

Models are downloaded once into the app cache `models/` directory with SHA-256 verification and
cached sidecars are written as `<audio>.analysis.v1` next to the audio cache file. If models or
network are unavailable, the pipeline degrades gracefully to DSP/metadata features and never blocks
playback.
