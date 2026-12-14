# Architecture

LDSA has three layers. Keep them separate; most of the historical bugs came
from a lower layer being reimplemented in a higher one.

```
bytes       superblock, frames, CRCs, index, extension, footer
reader      FrameLayout + FrameReader: the only frame walk
players     a player owns file-backed streaming, transport and DAC; this
            reference core stops at the frame reader
```

## The byte layer — `crates/ldsa-core/src/format.rs`

Responsible for turning bytes into `Superblock` and `Frame` values. It owns:

- `decode_header` and the single strict `validate_superblock_fields` gate;
- `verify_footer` (whole-stream CRC-64, archival paths only);
- `encode_core` and the rule that writer flags are derived from the output;
- `format::validate`, which refuses a model before it can write an unwalkable
  body;
- `read_extension` / `parse_extension` / `Priors`.

It does **not** walk frames any more. Both `decode` and `decode_frames` use
`FrameReader`.

## The reader — `crates/ldsa-core/src/frame.rs` & `fir.rs`

This is the single framing and decoding implementation, shared by `ldsa-core`,
`ldsa-cli`, players, and `ldsa-fast`:

- `FrameLayout` validates the index, the frame area, and the extension/footer
  boundary once (`Fixed` stride or `Indexed` offset table, zero gaps).
- `FrameReader<R: Read + Seek>` reads a header, verifies the header CRC-32C,
  checks body bounds, verifies the payload CRC-32C, and decodes channel blobs
  into a reusable `Frame`.
- `next_into(&mut Frame)` is the audio-thread form: after buffers have grown it
  does not allocate.
- **Integer-only, division-free decode (`fir.rs` + `codec.rs`):**
  - `ScaledLut` folds `bin_scale` (clamped `>= 1` so hand-built zero-scale
    models keep prediction sign) into the `8 × 256` `i32` lookup table, turning
    per-bit binning into `(|sum| >> 16)` with no per-bit multiply.
  - `RangeDecoder` refills 8 bytes at a time (`u64` buffer, `#[cold]` fill).
  - Multi-channel frames dispatch four adjacent tag-2 channels into
    `fir::unpack_quad_into` (4ch whole, 6ch as 4+2, 8ch as 4+4) and adjacent
    pairs into `fir::unpack_pair_into`, overlapping independent dependency chains
    and fusing DSF/MSB bit order directly into byte assembly.
  - `decode_frame_image_pair_into` lets multi-threaded readers decode two queued
    stereo frames across four chains in one loop.
- **Canonical audit mode (`0.18.0`):** `FrameReader::set_canonical`,
  `decode_frame_body_canonical`, `decode_frame_image_into_canonical`, and
  `decode_frame_image_pair_into_canonical` emit canonical MSB-first bytes
  directly into `AudioHasher::new_canonical`, eliminating the redundant byte
  bit-reversal pass on DSF archives during `audit`.
- Whole-file footer hashing is deliberately **not** in the reader. `open` on a
  streaming player checks the footer structurally in O(1); `verify_footer` is
  an explicit whole-file operation.

## Reference layers & `ldsa-fast` boundary

`crates/ldsa-core` owns the format, frame reader, scalar `k=8` codec, 64-tap FIR
codec (`1e-6` LPC conditioning + rounded `probs`), streaming DSF/DSDIFF adapters
(`DsfWriter` converts MSB-first DFF archives into standard LSB-first
`bitsPerSample = 1` DSF output), LDSAM v3 sidecar, and pure-Rust canonical
SHA-256 (`sha256.rs`). It has **zero external crates** and is licensed
**MIT OR Apache-2.0**.

The separate `ldsa-fast` crate sits strictly on top and adds nothing to the
wire:
- AVX2 (x86-64) and NEON (ARM64) FIR kernels with word-wise `pack_bits`;
- persistent multi-threaded encode pipeline with bounded job window, zero-clone
  `Arc` payload hashing, ordered `BTreeMap` writer, DSF/DSDIFF magic sniffing,
  and recursive `DIR OUTDIR` batch encoding;
- credit-bounded multi-threaded `audit` / `unpack` / `--verify` reader pairing
  queued stereo frames via `decode_frame_image_pair_into` and auditing via
  canonical MSB-first payloads.

`ldsa-fast` is **GPL-3.0-only** (with a commercial option) and depends on
`ldsa-core`, never the reverse. Hardware SHA-NI / ARMv8 SHA2 hashing is a
commercial-tier accelerator and is not part of the open crates.

## Error policy

- A layout error is fatal for the file.
- A frame error is recoverable by the caller: conceal it or abort.
- A writer error is fatal before any destination is replaced (atomic temp-file
  rename).
- An unknown flag, tier, major, or future minor is refused; it is never
  guessed. This build writes wire revision 2 and reads `1..=2`; the revision
  byte selects the superblock CRC span so revision-1 archives are never
  reinterpreted.

## What belongs where

- A new codec belongs in `codec.rs` / `fir.rs`; a new frame field belongs in the
  wire layout and `frame.rs`, never in a player.
- A new container feature gets a flag and a refusal path before it gets a
  reader fallback.
- A player may model DACs, clocks, and wire formats; it may not reinterpret
  container bytes.