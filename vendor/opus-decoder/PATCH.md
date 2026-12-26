# Local patch — `opus-decoder` 0.1.1

Source: crates.io `opus-decoder` 0.1.1
(checksum `15ae32c275dabb0cd2c863460bf349e9abc3568ba2abf0f9eb7b7d2edeeed07e`, MIT OR Apache-2.0).

The only source change is in `src/celt/vq.rs` (`extract_collapse_mask`): `mask |= 1 << i` on a
`u8` panicked in debug builds when the decoded block count exceeded 8
(`attempt to shift left with overflow`) on a long live Opus/WebM stream. The patched expression
`mask |= 1u8 << (i & 7)` matches the 8-bit truncation behavior of the reference C implementation
and release builds. This crate is wired through `[patch.crates-io]` in the root workspace and the
standalone Tauri workspace so release builds use the patched source deterministically.
