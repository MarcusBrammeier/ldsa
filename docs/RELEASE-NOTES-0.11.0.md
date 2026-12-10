# LDSA 0.11.0 — release notes

Minor release. The audio wire format is unchanged; revision-2 files are
unchanged. The LDSAM sidecar moves to version 2 and adds a per-chunk CRC-32C.

`ldsa-core`, `ldsa-cli` and `ldsa-fast` 0.10.0 have been yanked: 0.11.0 is the
replacement. LDSAM v2 sidecars are readable by 0.11.0 but not by 0.10.0;
audio containers are unaffected.

## Critical

- **Revision-1 64 KiB FIR files decode again.** v0.9.0 set
  `FLAG_BLOB_LEN32` on every default 65,536-byte frame but wrote the outer FIR
  `[tag][len]` length as u16. v0.10.0 read it as u32 whenever the flag was set,
  so every default archive from v0.9.0 and `ldsa-fast` v0.9.1 failed with
  `fir channel runs past the body`. The reader now gates the outer width on
  `version_minor >= 2`; the inner k=8 blob still honours `BLOB_LEN32`.
  `crates/ldsa-core/tests/fixtures/rev1-fir-64k.ldsa` is a real v0.9.0
  one-frame file and `revision_one_64k_fir_archives_still_decode` pins it.

## Correctness

- `.dff` `ldsa pack` prints `HASH verified` instead of `verified`. The check
  compares the stored HASH against the source digest; it does not decode the
  frames. `.dsf` packing still decodes every frame, and `ldsa audit` verifies
  the archive.
- **DSDIFF no longer loads the whole file.** `ldsa convert` and `ldsa pack` on
  `.dff` now parse the header with seeks and read one interleaved audio block
  at a time (`ldsa_core::dff::DffStream`). Output is byte-identical to the old
  in-memory path; on a 242 MB DSDIFF, `convert` peak RSS fell from 486 MiB to
  10.8 MiB, and `pack` on a 30.8 MB file fell from 62.2 MiB to 10.8 MiB.
- **DSDIFF output streams too.** `ldsa unpack --dff` now writes the single
  interleaved `DSD ` chunk frame by frame with `ldsa_core::dff::DffWriter`
  instead of decoding the archive and building the whole `.dff` in memory. It
  uses the same ordered parallel pipeline as `unpack` to DSF; the output is
  byte-identical to `write_dff`, pinned by a core test.
- **`ldsa convert` writes a `HASH`.** The raw output now carries the canonical
  digest of the source master; the minimal `raw.ldsa` conformance vector stays
  HASH-free by design.
- **`ldsa-fast --verify` is parallel.** The temporary archive is decoded on the
  same `--threads` count as the encode, one contiguous range per worker, with
  the source compared in order.
- **Non-palindromic vector.** `tests/vectors/pattern.dsf` and `pattern.ldsa`
  are a committed xorshift source and its raw container; the conformance suite
  checks it is neither byte- nor bit-palindromic.
- **Expanded vector matrix.** Current-wire 64 KiB `BLOB_LEN32`, `FOOTER`,
  fast-start, standalone k=8, six-channel, a non-byte-multiple tail and a FIR
  fallback are committed. `CANONICAL-HASHES` carries the expected master digest
  for every source/container; `tests/vectors/invalid/` carries malformed
  fixtures.
- **Fuzzing and CI.** The corpus is seeded with revision-2 and LDSAM-v2 files;
  `ldsa-fast` has a differential fuzz target; CI tests ARM64, macOS and Windows.
  `benchmarks/sweep.sh` reproduces the encode sweep.
- `decode_frame_at` rejects a header whose stored index differs from the
  requested index.
- `context_k != 0` without a `PRIO` table is rejected; `PRIORS` on an
  uncompressed file is rejected by `decode_header`, not only by `decode`.
- `attach_chunk_file_source` restores the old extension block if the replacement
  write fails, so a failed tag attach cannot leave a PRIO-coded archive without
  its table.

## Specification

- The PRIO section now describes the shipped u8 update
  (`w = p * 257`, code with `w >> 5`, store `(bump(w, bit) >> 8) as u8`), not a
  u16 runtime state. This is the semantics the reference encoder has always
  used; a clean-room implementation following the old text diverged on the
  second bit.
- `BLOB_LEN32` is required at `payload_bytes + 3 > 65,535` (65,533 and above),
  not only at 65,536.
- PRIO v2 is valid in revision 1 and later.
- LDSAM version 2 adds a CRC-32C over every chunk body. Version 1 sidecars,
  which have no chunk CRC, remain readable; writers emit version 2.
- `HASH`, `ID3 ` and private chunks are documented under the extension block;
  the `ID3 ` FourCC (trailing space) and the `ORIG` key order are explicit.
- LDSAM chunk schemas for `TAGS`, `CUES` and `LOUD`; `base.ldsam` is now
  version 2 and conforms
  (`TAGS` no longer carries artist/album, `ORIG.tool` is an object).

## Packaging

- `ldsa-core`, `ldsa-cli` and `ldsa-fast` are 0.11.0. Publish in that order:
  `ldsa-fast` pins `ldsa-core` 0.11.0.
- `rust-version = "1.87"` and `homepage` are set in all manifests.
- `cargo install ldsa-fast` no longer installs `ldsa-fast-bench`; it is behind
  the `bench` feature.
