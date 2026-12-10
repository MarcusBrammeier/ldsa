# LDSA 0.12.1 — release notes

Patch release. Wire revision 2 is unchanged: 0.11.x and 0.12.0 archives decode
identically, and `ldsa pack` writes the same bytes for the same input.

This release closes the findings of the independent 0.12.0 audit.

## Integrity

- **Encoders validate their input.** `encode_fir`, `encode_fir_with_config` and
  `encode_with_priors` now run `validate` and panic on an inconsistent
  `Container` (for example a frame whose index is not its position) instead of
  writing an archive this crate would refuse to decode. The return type is
  unchanged; only invalid, hand-built containers are affected.
- **`PRIO` cannot be attached to a `FLAG_FIR` or uncompressed archive.**
  `attach_chunk` and `attach_chunk_file_source` previously set `FLAG_PRIORS`
  unconditionally, producing a file whose flags the decoder rejects.
- **Zero probability bytes are clamped.** A caller-built `FirModel` with
  `probs[bin] == 0` collapsed the coder interval and hung the encoder. This was
  reachable only through the Rust API: `FirModel::from_bytes` already rejects
  such a model on the wire, so no file could trigger it. `codec::encode_fir_into`
  now clamps to `p8 = 1`.
- **DSDIFF size arithmetic is fully checked**; layering `checked_add` around an
  expression that could overflow first did not actually bound the size.

## Streaming and CLI

- **`ldsa pack` preserves a `.dff` `ID3 ` tag**, as `ldsa convert` already did.
- **`--threads` on `pack` and `convert` is an error.** Both commands are
  single-threaded and the flag was silently ignored.
- **A trailing value-taking flag is an error** (`--frame-bytes`, `--stride`)
  rather than a silent default.
- **`convert` reports the file size on disk**, including an attached tag.
- **DSF robustness.** `DsfStream::open` rejects a data chunk that runs past EOF,
  `DsfWriter::finish` refuses a short stream instead of zero-filling it, and
  `parse_dsf` now agrees with `read_metadata`/`tag_range` that a metadata offset
  exactly at EOF is corrupt.
- `superblock_crc` documents and asserts its 64-byte input.

## Fixes to the fixtures and docs

- `genvec` corrects the FIR tag-1 lsb polarity. The committed vectors are
  byte-identical, because the fixture bytes are palindromic and the bug was
  latent.
- The README quickstart uses an existing vector; benchmark ratios now match the
  table (1.88× / 1.64×); `sixch` is described as 6-channel; `SECURITY.md` and
  `BENCHMARKS.md` version strings are current.
- `homepage` points at docs.rs, so Cargo no longer warns that it duplicates
  `repository`.

## Packaging

- Windows release archives are `.zip`; other targets remain `.tar.gz`.
  Checksums, provenance attestations and checksum sums cover both.
- Added `CODE_OF_CONDUCT.md` and set repository topics and homepage.
