# Changelog

## 0.17.0 — 2026-12-11

Decode release. **Wire revision 2 is unchanged and the encoder is untouched:**
0.17.0 writes byte-identical archives to 0.16.0, and 0.16.0 archives decode
byte-identically.

- **`ScaledLut`.** The per-frame `bin_scale` is folded into the 8×256 byte-LUT,
  so decode's bin is `(|sum| >> 16)` and the multiply leaves the per-bit
  critical path. Exact: `|pred| ≤ 8192`, `scale ≤ 65535`, max `536.8M < i32::MAX`.
- **8-byte range-decoder refill.** `RangeDecoder` keeps a `u64` lookahead
  instead of `u32`, halving `fill()` calls; `fill` is `#[cold]`.
- **Four-chain cross-frame decode.** New `fir::unpack_quad_into` decodes two
  stereo frames (four tag-2 chains) in one loop;
  `frame::decode_frame_image_pair_into` selects it when both bodies are all
  tag-2, and `ldsa-fast` workers take a second already-queued frame. Every other
  shape falls back to the single-frame decoder.
- **Measured (i5-9500, 136.0 MB DSD64, medians of 5):** unpack 1t 6.343 → 4.907 s
  (**21.4 → 27.7 MB/s**, −22.6%); 6t 1.222 → 0.972 s (**111 → 140 MB/s**, best
  151); audit 1t −22.0%; DSD128 unpack 1t −22.1%. WavPack 5.8.1 on the same
  track: 16.2 MB/s at 1 thread, 45.4 MB/s multithreaded (**1.71× / 3.08×**).
- **API:** new public `unpack_quad_into` / `decode_frame_image_pair_into`; a
  hand-built `FirModel { bin_scale: 0 }` keeps the prediction sign.
- **Tests:** 126 core/CLI tests, 18 `ldsa-fast` tests, clippy clean. Decode is
  byte-identical across 1t, 6t, scalar and paired paths.

## 0.16.0 — 2026-12-11

Density release. **Wire revision 2 is unchanged and the decoder is untouched**;
the encoder now fits better weights, so `.ldsa` output changes (smaller) and
fixtures regenerate.

- **Drop the 1e-3 diagonal loading (1e-6 now).** `lpc_full` multiplied `r[0]` by
  1.001 before Levinson. That regularisation is ~1000x the conditioning the
  data needs, and on the near-null directions a 5th-order shaper creates it
  biased the solve away from the least-squares optimum. End-to-end `ldsa pack`:
  **-8.34%** on the worst quiet DSD64 track, -6.73% and -6.92% on the next two,
  -1.54% on a dense DSD64 file, -1.98% on a DSD128 loser, -5.9% to -6.8% on
  the DSD128 rock tracks.
- **10-file public corpus (2.21 GB, DSD64–DSD256): -3.60%.** Density 2.0414x ->
  **2.1176x**; the set was 2.67% larger than WavPack `-h` and is now **1.03%
  smaller**. The six DSD256 files move from 0.96–4.22% behind to 0.15–2.68%
  ahead, and soundliaison-someday from 4.10% behind to 1.79% ahead.
- **Category samples (16 files per rate, size-stratified):** DSD64 **-3.45%**
  (size -8.9% versus WavPack, was -5.7%), DSD128 **-1.99%** (size -1.0% versus
  WavPack, was +1.0%). The full 183-file re-run is still pending.
- **25-file stress sample (8.09 GB): -4.16%**, every file smaller; the sample's
  WavPack position moves from -2.67% to -6.73%.
- **`probs` rounding.** The stored `p11 / 8` is rounded instead of truncated, so
  the transmitted byte no longer biases every bin downward by up to 7/2048.
- **Tests.** New `tests/pathological.rs` runs silence, `FF`, `55`, `AA`, `33`,
  `0F`, `03` and PRBS through `fit`, `fit_sampled`, `pack` and `unpack`; core is
  now 125 tests.
- **Unchanged:** encode, verify, audit and unpack speed (3.03 s vs 3.13 s at 6t
  on a 136 MB file; CPU 553–566%), and old 0.15.0 archives still audit and
  unpack byte-identically.

## 0.15.0 — 2026-12-11

Throughput release. **No wire change and no output change:** `.ldsa` stays at
revision 2, and the encoder writes byte-identical archives to 0.14.1 (verified
on DSD64 stereo, DSD64 six-channel and DSD128 sources). Density is untouched.

- **Encode pipeline (`ldsa-fast`).** The streaming encoder no longer stops the
  world per batch: one persistent worker pool for the whole file, a bounded job
  window, an ordered writer, and an `Arc`-shared payload for the hasher instead
  of a deep copy per frame. Six-thread encode no longer idles a core
  (483% CPU → 569–588%).
- **Two-channel lockstep decode (`ldsa-core`).** Stereo FIR frames decode both
  channels in one loop — two histories, two LUTs, two range decoders — so the
  out-of-order engine overlaps both dependency chains. In the permissive crate,
  so the reference CLI and any player built on it get the speedup too.
- **DSF bit order fused into decode; DFF zero-copy in the encoder.** The
  post-decode `reverse_bits` walk is gone on the paired path, and an MSB-first
  source is no longer copied per channel.
- **Word-wise `pack_bits`.** Eight payload bytes are one `u64`; a big-endian
  load and a 64-bit reverse replace 64 branchy bit tests.
- **Tests.** Eight new channel-pairing tests (mono, 3ch, 5ch, mixed-tag frames,
  and the pair kernel in both bit orders) pin the pairing rule.

Measured on the reference host: encode 6t +21–45%, single-thread decode +51–56%,
6-thread decode +48–52%. `docs/BENCHMARKS.md` carries the current matrix.

## 0.14.1 — 2026-12-10

Patch release. No wire change; `.ldsa` revision 2 and LDSAM v3 are unchanged.

- `ldsa-fast unpack --threads` is validated as 1..=64 instead of silently
  clamping; 0 and values above 64 exit 2 like `encode` and `audit`.
- `ldsa` usage errors print the full arity range (`1..=2`, not `1..=`) and exit
  2: extra positional arguments, cross-subcommand flags and unknown options.
- `ldsa-fast verify` no longer prefixes the worker's message twice.
- `spec/SPEC.md` status line and `docs/TESTING.md`'s test count now match the
  0.14.x tree.

## 0.14.0 — 2026-12-10

LDSAM v3 (wire change; readers still accept v1 and v2) and the Volume IV
clean-up.

- **LDSAM v3:** the per-chunk CRC-32C now covers `fourcc || len_le || payload`
  instead of the payload alone, so a flipped fourcc or length can no longer
  silently rename, truncate or hide a metadata chunk. `base.ldsam` and the
  invalid chunk-CRC vector are regenerated for v3.
- **`ldsa info --json`:** the `HASH` reader capped the extension block at
  `EXT_MAX` instead of the 12-byte header plus `EXT_MAX`, rejecting the top 12
  valid block sizes and reporting `"hash": null`. Fixed.
- **CLI arity and flags:** `ldsa audit *.ldsa` now rejects extra file arguments
  instead of auditing only the first and exiting 0; flags belonging to another
  subcommand are rejected rather than ignored.
- **Unpack temp-file safety:** the writer is dropped before a failed temp file
  is unlinked, so Windows no longer leaks a `*.tmp` on a decode error; `audit`
  now fails when the decoded frame count differs from the superblock.
- **DSDIFF:** channel identifiers follow DSDIFF 1.5 (`C` padded to four bytes,
  centre in slot 2 for 3ch/5ch); the streaming writer no longer narrows the
  audio length through `usize`.
- **Extension block cap:** removed a redundant `FOOTER_LEN` allowance from the
  reader; frame spans use checked arithmetic.
- `.gitattributes` keeps `tests/vectors` byte-exact on Windows checkouts.
- The sanitized reference benchmark is in `docs/BENCHMARKS.md`; per-file
  corpus data stays private.

## 0.13.1 — 2026-12-10

Wire revision unchanged. Fixes one regression from 0.12.1 and the audit findings
on 0.13.0.

- **`DsfWriter::finish` accepts short captures again.** The 0.12.1 short-stream
  guard compared buffered bytes against the full padded 4 KiB block instead of
  the audio bytes still owed, so any archive built from a frame smaller than a
  DSF block (for example a 512-byte capture through `from_planar`) failed to
  unpack. The requirement is now `bits.div_ceil(8)` minus the bytes already
  written, with saturating arithmetic. Covered by two regression tests, one at
  the writer and one through `from_dsf` → `encode_fir` → decode.
- `ldsa audit` prints the ok-frame count with `saturating_sub`, so a
  reader-level failure can never underflow the display.
- Removed the unreachable `--threads` branches left in the `convert` and `pack`
  arms after 0.13.0 made the flag an unknown option.
- Docs: `TESTING.md` count (113 passed, 1 ignored), `ARCHITECTURE.md` names
  `format::validate` and describes the threaded reader and `stream.rs`; README
  wording no longer calls `ldsa-fast` only an encoder.

## 0.13.0 — 2026-12-10

Wire revision unchanged. This release moves threaded decode to the accelerated
tier, so the permissive CLI is single-threaded end to end.

- **Licence boundary: threaded decode moved out of the permissive CLI.**
  `ldsa audit --threads` and `ldsa unpack --threads` are gone from `ldsa-cli`;
  every command it ships (`info`, `audit`, `convert`, `pack`, `unpack`) is now
  single-threaded, matching `ldsa-core`. The threaded reader lives in
  `ldsa-fast` as `ldsa-fast audit` / `ldsa-fast unpack`.
- **Shared preamble.** The file-backed header/index/extension/footer validation
  that both CLIs need moved into `ldsa_core::stream::plan_file`, so the scalar
  and threaded readers accept and reject exactly the same files.
- `ldsa_core::stream::frame_span` is public: offset/length of a frame under a
  validated layout.
- Reference benchmark results and method are in `docs/BENCHMARKS.md`.

## 0.12.1 — 2026-12-10

Wire revision unchanged. Fixes from the 0.12.0 independent audit.

- `encode_fir*` and `encode_with_priors` run `validate`; a hand-built container
  with out-of-order frames is refused (panic) instead of being written as an
  archive this crate cannot decode.
- `attach_chunk*` refuses `PRIO` on a `FLAG_FIR` or uncompressed archive, which
  previously set flags the decoder rejects.
- `codec::encode_fir_into` clamps a zero probability byte (only reachable from a
  hand-built `FirModel`; wire models are already rejected by `from_bytes`).
- `ldsa pack` preserves a `.dff` `ID3 ` tag, as `convert` already did.
- `ldsa pack --threads` is an error; it was advertised and ignored.
- A trailing value-taking flag (`--frame-bytes`, `--stride`) is an error rather
  than a silent default; `convert` reports the post-tag file size.
- `genvec` fixes the FIR tag-1 lsb polarity (byte-identical on current vectors).
- DSDIFF form-size arithmetic is fully checked; `sweep.sh` no longer divides by
  a zero-second clock.
- DSF robustness: `DsfStream::open` rejects a data chunk that runs past EOF,
  `DsfWriter::finish` refuses a short stream instead of zero-filling it, and
  `parse_dsf` now agrees with `read_metadata`/`tag_range` that a metadata
  offset exactly at EOF is corrupt. `superblock_crc` documents and asserts its
  64-byte input.
- CI: Windows release archives are `.zip`; repository topics and homepage are
  set; a Code of Conduct was added.
- Docs: quickstart uses an existing vector, benchmark ratios match the table,
  `SECURITY.md`/`BENCHMARKS.md` version strings updated, `sixch` described as
  6-channel; `homepage` points at docs.rs so Cargo stops warning.

## 0.12.0 — 2026-12-10

Wire revision 2 unchanged. Conformance vectors expanded (standalone k=8,
PRIO v2, `HASH`, non-zero layout, FIR tag 1); the vector hashes therefore differ
from 0.11.1.

- DSDIFF ingest preserves top-level `ID3 ` chunks; 5.1 channel IDs follow the
  DSDIFF standard; the chunk walk is capped.
- `from_dsf` writes the current minor version for non-zero layouts.
- `sweep.sh` is portable to macOS/BSD, writes beside the output, records output
  bytes and ratio, and adds WavPack `-h`/`-hh` rows.
- Doctest examples on docs.rs; licensing/security pointers and Discussions.
- Tag-triggered release workflow with Linux/macOS/Windows/ARM64 artifacts,
  checksums and build provenance.

## 0.11.1 — 2026-12-10

Integrity and robustness patch. Wire revision 2 unchanged; 0.11.0 archives
decode identically.

- Reject unindexed gaps before frame 0, between frames and in zero-frame
  archives (previously `audit` could report `CLEAN`).
- Reject nonzero `LEND`, `PRIO` and `HASH` reserved/flag bytes.
- Record the declared DSF bit count and hash the master, not padding, in
  streaming ingest.
- Charge the frame index in the streaming k=8 decision, restoring in-memory
  parity and the 0% expansion cap.
- Validate channels, payload size, frame index and extension-chunk count before
  writing; bound streaming `frame_bytes`.
- Refuse unrepresentable runtime-k payloads instead of emitting silent garbage.
- Checked 32-bit offset conversions across DSF/DSDIFF, framing and the CLI.
- Atomic CLI outputs with same-file guards; DFF tag passthrough; bounded
  `info` reads; strict option and `--frame-bytes` parsing; JSON escaping.
- `RawWriter` no longer retains frame offsets it never writes.
- Added regression tests for every finding.

## 0.11.0 — 2026-12-09

First public release after the repository history reset. The audio wire remains
revision 2; the LDSAM sidecar moves to version 2 with a per-chunk CRC-32C.
Version 1 sidecars remain readable. The 0.10.0 and older crates are yanked;
0.10.1 was never published.

- **LDSAM chunk CRC.** Every sidecar chunk in version 2 carries a CRC-32C over
  its body. A corrupt chunk is rejected by name; version 1 sidecars (no chunk
  CRC) still parse. `base.ldsam` is now version 2.

- **Fixed a revision-1 read regression.** v0.9.0 set `FLAG_BLOB_LEN32` on every
  default 65,536-byte frame but wrote the outer FIR channel length as u16.
  v0.10.0 read that length as u32 whenever the flag was set, so it rejected
  every default archive written by v0.9.0 and `ldsa-fast` v0.9.1. The reader now
  gates the widened outer length on `version_minor >= 2` and keeps the wide
  width for the inner k=8 blob. A real v0.9.0 one-frame fixture pins it.
- `.dff` pack now prints `HASH verified`, not `verified`: the digest check
  catches an audio/padding/bit-count mismatch but not a corrupt frame. The
  `.dsf` path still decodes every frame; `ldsa audit` is the frame verifier.
- `ldsa convert` and `ldsa pack` on DSDIFF now stream one interleaved block at a
  time through `ldsa_core::dff::DffStream` instead of loading the whole file.
  Output is byte-identical; peak RSS fell from 486 MiB to 10.8 MiB on a 242 MB
  `.dff`.
- `ldsa unpack --dff` now streams the interleaved `DSD ` chunk through
  `ldsa_core::dff::DffWriter` on the ordered parallel pipeline, instead of
  decoding the archive and building the whole `.dff` in memory.
- `ldsa convert` now attaches the canonical `HASH` to its raw output. The
  minimal `raw.ldsa` conformance vector stays HASH-free by design.
- `ldsa-fast --verify` decodes the temporary archive on the same thread count
  as the encode; each worker owns a contiguous frame range and the source is
  compared in order.
- `pattern.dsf`/`pattern.ldsa` add a committed non-palindromic vector; a
  byte-reversal or bit-reversal bug cannot hide in the two-value `base.dsf`.
- The vector matrix now covers current-wire 64 KiB `BLOB_LEN32`, `FOOTER`,
  fast-start, standalone k=8, six-channel, a non-byte-multiple tail, and a FIR
  fallback. `CANONICAL-HASHES` publishes the expected master digest for every
  source/container.
- Committed malformed fixtures under `tests/vectors/invalid/`; the fuzz corpus
  is seeded with revision-2 and LDSAM-v2 files.
- CI tests ARM64/macOS/Windows; `ldsa-fast` has a differential fuzz target
  asserting byte-identical output against the core.
- `decode_frame_at` refuses a frame whose header index does not match the
  requested index.
- `context_k` must be 0 when no `PRIO` table is present; `PRIORS` on an
  uncompressed file is rejected in `decode_header`, not only in `decode`.
- `attach_chunk_file_source` restores the old extension block if the replacement
  write fails.
- SPEC: corrected the PRIO u8 update, the `BLOB_LEN32` threshold, the
  revision-2 wording, the HASH/ID3/private chunk placement, the `ORIG` key
  order, and added LDSAM chunk schemas.
- `base.ldsam` is now version 2 with per-chunk CRC-32C; it still carries no
  artist/album in `TAGS`, and `ORIG.tool` is an object. Vectors and `SHA256SUMS`
  regenerated.
- `ldsa-fast`: PID-scoped temp file, canonical source-path check, `--threads`
  clamped to 1..=64, benchmark bin behind a `bench` feature, and the
  `LDSA_PRED_SIMD` override honored in the fused encoder.
- Docs: stale status strings, the broken `ORIG-CHUNK` link, the duplicate
  TRADEMARK file, MSRV/homepage fields, CI parity, `SECURITY.md`, issue
  templates, and the tier-1 benchmark row.

## 0.10.0 — 2026-12-09

Wire revision 2: widened superblock CRC (bytes 60..64) and widened 64 KiB FIR
channel lengths. Pre-1.0 audit fixes across framing, bounds and durability.
See `docs/RELEASE-NOTES-0.10.0.md`.

## 0.9.1 — 2026-12-08

Licensing, docs and naming cleanup. See `docs/RELEASE-NOTES-0.9.0.md` and the
0.9.1 notes in the `ldsa-fast` repository.

## 0.9.0 — 2026-12-08

First public release: LDSA container, scalar codec, DSF/DSDIFF adapters, LDSAM
sidecar. See `docs/RELEASE-NOTES-0.9.0.md`.
