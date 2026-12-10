# LDSA 0.14.0 — release notes

LDSAM v3 plus the Volume IV audit clean-up. The `.ldsa` audio wire is unchanged:
revision 2 containers and rev-1 readers are untouched.

## LDSAM v3

The per-chunk CRC-32C now covers the chunk header as well as the payload:
`fourcc[4] || len_le[8] || payload[len]`. A flipped fourcc previously parsed
cleanly (for example `PROC` -> `NOOP`) and silently hid the chunk; a flipped
length could retarget it. Version 3 sidecars are written; version 2
(payload-only CRC) and version 1 (no chunk CRC) sidecars remain readable.
`tests/vectors/base.ldsam` and `invalid/bad-ldsam-chunk-crc.ldsam` are
regenerated against v3.

## Reader and CLI fixes

- `ldsa info --json` no longer reports `"hash": null` for a valid extension
  block whose total size is `12 + EXT_MAX`; the cap was off by 12 bytes.
- `ldsa audit *.ldsa` now rejects extra positional arguments instead of
  auditing only the first file and exiting 0; flags belonging to another
  subcommand are rejected.
- `ldsa unpack` (and `ldsa-fast unpack`) drop the writer before removing a
  failed temp file, fixing a Windows handle leak; `audit` now fails when the
  decoded frame count differs from the superblock.
- DSDIFF channel identifiers use the DSDIFF 1.5 names (`C` padded to four
  bytes; centre in slot 2 for 3ch/5ch), and the streaming writer keeps the
  audio length in `u64`.
- Extension-block and frame-span bounds use the spec's 12-byte header allowance
  and checked arithmetic.
- `.gitattributes` disables EOL conversion for `tests/vectors`, so
  `SHA256SUMS` matches on Windows checkouts.

## Benchmarks

The sanitized reference run and method are in `docs/BENCHMARKS.md`; the corpus
is private, so only aggregate results are published. `benchmarks/sweep.sh`
reproduces the sweep on a local corpus.
