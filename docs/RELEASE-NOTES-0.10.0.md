# LDSA 0.10.0 — release notes

**Date:** 2026-12-09
**Version:** 0.10.0 — pre-1.0 semver bump because the wire revision changed and
0.9.0 readers refuse revision 2 files
**Wire:** revision 2, not frozen. Readers accept 1 and 2.
**Licence:** core/CLI `MIT OR Apache-2.0`; spec `CC BY 4.0`; vectors `CC0 1.0`

0.10.0 fixes the defects an independent audit of the 0.9.0 wire and encoders
reported. The companion accelerated encoder ships separately as
`ldsa-fast` 0.10.0 and carries the same framing fix.

Every item is covered by a test in `crates/ldsa-core/tests/regressions.rs`, by
the CLI tests, or by a conformance vector.

## Wire

Revision 2. The only layout change is the superblock CRC span: `[0..48] ++
[52..60]` becomes `[0..48] ++ [52..64]`, so the reserved bytes and `context_k`
are authenticated instead of merely validated. The revision byte selects the
span, which means **revision-1 files keep verifying under the old span** — no
published revision is reinterpreted. `MIN_READ_MINOR` and `VERSION_MAX_MINOR`
make the accepted range explicit, and feature gates now compare against their own
`*_MIN_MINOR` constant rather than the current revision, which was a latent trap:
bumping the revision would otherwise have invalidated rev-1 FIR files.

Readers older than 0.10.0 refuse revision 2. There is no compatibility shim and
none is possible: the CRC is the thing that changed.

## Data integrity

- **`.dff` packing padded the master and hashed the padding.** A 32,870-byte
  DSDIFF became a 131,164-byte DSF on unpack, reported 0.19 s instead of
  0.05 s, and its canonical `HASH` described `0x69` filler rather than the audio.
  `ldsa pack` still printed `verified`, and `ldsa audit` still said `CLEAN`,
  because the hash was self-consistent over the wrong bits. The delimiter is now
  the true bit count: the last frame is written through `FirWriter::finish`'s
  tail path, so `total_bits_per_channel` and `HASH` both stop at real audio.
  The same bug existed in `ldsa convert` and is fixed there too.
- **`ldsa pack` printed `verified` for `.dff` without reading anything back.**
  It now checks the stored `HASH` against a digest of the source container,
  which catches an audio/padding/bit-count mismatch but not a corrupt frame;
  the `.dsf` path still decodes every frame as it writes, and `ldsa audit` is
  the frame-level verifier. The `.dff` output says `HASH verified` rather than
  claiming a decode that did not happen.

## Framing

- **A FIR channel needs `tag + length + data`, so a 65,536-byte channel cannot
  describe itself in a `u16`.** The encoder emitted a narrow prefix even when it
  set `FLAG_BLOB_LEN32`, and header validation capped the body one byte per
  channel short of what a verbatim channel needs. Between the two, **no legal
  frame size could hold an incompressible FIR channel**: 4–32 KiB frames failed
  on the cap, 64 KiB frames failed on the truncated length. `FLAG_BLOB_LEN32` is
  now emitted exactly when `payload_bytes + 3 > 65535`, written by one shared
  `push_channel_len`, and the reader uses the width the flag names.
- Re-encoding a decoded container left the source's mode flags on the frame
  builder, so a FIR file re-encoded as RAW emitted tagged bodies under an
  "uncompressed" superblock. The frame writer now takes the flags computed for
  *this* file.

## Verification

- `ldsa audit` and `ldsa unpack` skipped the `LEND` footer entirely, so the
  archival verification command did not verify the whole-stream digest, the
  footer's frame/bit counts, an unflagged `PRIO` chunk, or a frame whose header
  index disagreed with its position. All four are enforced now, and the footer
  digest is computed incrementally so it costs one buffer, not the file.
- Three separate extension-block parsers disagreed on the chunk-count cap,
  duplicates, truncated footers and trailing bytes. They are now one function,
  `format::each_chunk`, with one contract: cap 64 chunks, `EXT_MAX`, CRC over
  the whole area, no duplicates, and no unaccounted bytes after the last chunk.
- `decode_frame_at` computed the last frame's end from `index_offset`, so the
  final frame of every RAW and `FAST_START` file failed to decode by index.

## Hardening

- Frame buffers are bounded by `max_frame_body_len` before allocation. A crafted
  index entry used to ask for a 2 GB `vec![0u8; len]` before the frame header was
  ever parsed.
- Extension reads are bounded and use `take`, in `read_chunk_file` and
  `attach_chunk_file_source`. A crafted `extension_offset` on a multi-gigabyte
  sparse file used to pull the whole file into RAM.
- `attach_chunk_file_source` builds the replacement block before truncating. An
  I/O error while streaming a new body used to destroy the existing block — and
  with it the `PRIO` table, without which the coded frames cannot be decoded.
- `ldsa pack` and `ldsa convert` write `OUT.part` and rename on success, so a
  failed encode no longer leaves a truncated archive where a healthy one was.
- `validate_superblock_fields` rejects the combinations two readers could
  interpret differently: `FIR` with `PRIORS`, `PRIORS` without `EXTENSIONS`,
  `FIR` on an uncompressed file, and an extension pointer that disagrees with its
  flag. `context_k` above 8 is rejected without a `PRIO` table.
- DSDIFF header parsing compares the declared form size against the physical
  stream length; seeking past EOF had made a 102-byte file claiming 100 MB of
  audio parse cleanly. DSF metadata pointers must clear the audio payload:
  `metadata_offset = 1` was accepted by `tag_range` and `read_metadata` while
  `parse_dsf_with_meta` rejected it, so the CLI copied the master in as artwork.

## Codec

- `fold_counts` / `fold_counts_in_place` summed the wrong bit. The context index
  keeps the newest bit in the LSB, so folding to a lower order must drop the
  *oldest* (MSB) bit; the code dropped the newest one — the most predictive bit
  in a one-bit stream — and the doc comment described the wrong rule to anyone
  reading it. Encoder-only, PRIO-only, no wire change, but any previously trained
  table was built from the wrong children. A corrected fold now reproduces direct
  training at the target order exactly; the pre-0.10.0 fold produced a table that
  *lost* 3.9% instead of saving it, which `archive_k`'s expansion gate then
  dropped, so the feature read as inert rather than broken.

## Documentation

- `SPEC.md`: the FIR predictor wrote `predicted = (pred >= 0)`, which as a
  boolean yields 1 and inverts every residual; it now states
  `predicted = 0 if pred >= 0 else 1` and says why. The `PRIO` v2 flat prior is
  pinned to table byte 128 (`p0_16 = 32896`, coder probability 1028), not
  "0.5". Both checksums are specified by parameter. The `BLOB_LEN32` rule and
  the extension chunk cap are now stated normatively, because the specification
  was right about the wide prefix and the implementation was not.

## Compatibility summary

| | 0.9.0 → 0.10.0 |
|---|---|
| Revision 1 files | read and verify unchanged |
| Revision 2 files | new; rejected by 0.9.0 readers |
| Re-encoded FIR→RAW / FIR→k8 | now valid; previously corrupt |
| `.dff` archives made with 0.9.0 | contain 4× padding and a padded `HASH`; re-pack them |
| 65,536-byte verbatim FIR frames | now decode; previously unreadable by any version |

Archives produced by 0.9.0 from `.dsf` sources are unaffected: rev 1 still reads,
and their `HASH` was always computed from the true bit count. `PRIO` tables
trained with 0.9.0 were folded the wrong way if a reduced order was selected;
retrain them to recover the compression the fold was meant to give.
