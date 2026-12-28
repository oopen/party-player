# Third-Party Notices

Party Player is licensed under the **GNU Affero General Public License v3.0 or later**
(`AGPL-3.0-or-later`). See [`LICENSE`](LICENSE). The corresponding source code is available at:

<https://github.com/oOpen/party-player>

This file summarizes third-party components and models distributed with or downloaded by Party
Player. The full dependency inventory (with versions and package URLs) is emitted by
`node scripts/generate-sbom.mjs` as a CycloneDX SBOM in CI release artifacts.

## Rust crates

The Rust workspace depends on the crates recorded in `Cargo.lock`. Major components include:

| Component | License |
|---|---|
| Tauri, Wry, Tao, tauri-runtime-wry, tauri-utils | MIT OR Apache-2.0 |
| `tauri-plugin-updater`, `tauri-plugin-opener` (desktop/Android update plumbing) | MIT OR Apache-2.0 |
| serde, serde_json, tokio, axum, tower, hyper, reqwest, rustls | MIT OR Apache-2.0 |
| rodio | MIT OR Apache-2.0 |
| cpal | Apache-2.0 |
| Symphonia (audio codecs/containers) | MPL-2.0 |
| `souvlaki` (desktop media controls) | MIT |
| `opentunnel` | MIT |
| `innertube-rs`, `rsoundcloud` | MIT / Apache-2.0 (see their repositories) |
| `rten`, `rten-onnx`, `rten-tensor` | MIT OR Apache-2.0 |
| `beat-this` | MIT |
| `opus-decoder` (vendored patch under `vendor/opus-decoder`) | MIT OR Apache-2.0; derived from Xiph.Org libopus (BSD-3-Clause) |

License texts and copyright notices for each crate are available from the crate sources listed
in `Cargo.lock` and the generated SBOM. If a dependency's license is dual-licensed, Party
Player is distributed under the AGPL-3.0-or-later terms of the combined work; the dependency
remains available under its own terms.

## ONNX analysis models

Party Player downloads these model data files at runtime into the app cache (verified by
SHA-256) for local beat/style analysis:

- **Beat This!** — `beat_this_small.onnx` and `mel_spectrogram.onnx`, via
  `danigb/beat-this-rs` / Beat This! (MIT). Beat This! by the Institute of Computational
  Perception, Johannes Kepler University Linz; see the upstream project for full attribution.
- **PANNs MobileNetV2 AudioSet** — `panns_mnv2.onnx`, via the `minhducjp/webdonhac-models`
  distribution of PANNs (Pretrained Audio Neural Networks) / AudioSet labels (CC BY 4.0).
  Original work by Qiuqiang Kong et al.; AudioSet ontology by Google.

The models are data assets downloaded from their upstream URLs configured in
`crates/party-analysis/src/lib.rs`, not executable code. Their inclusion or download does not
change their original licenses.

## JavaScript/TypeScript packages

The Master frontend uses packages recorded in `pnpm-lock.yaml`, including Svelte and SvelteKit
(MIT), `@tauri-apps/api` and `@tauri-apps/cli` (MIT OR Apache-2.0), Lucide icons (ISC),
Tailwind CSS (MIT), clsx (MIT), tailwind-merge (MIT), Vite (MIT) and TypeScript (Apache-2.0).
See the generated SBOM and package lockfile for the complete resolved list.

## Services and content

YouTube and SoundCloud are third-party services used through their public/embedded clients by
the app's provider layer. Party Player is not affiliated with or endorsed by YouTube, Google,
or SoundCloud. Users are responsible for complying with the terms and rights applicable to
content they search, queue or play.
