# LDSA 0.13.1 — release notes

Patch release. Wire revision 2 is unchanged and `ldsa pack` writes the same
bytes for the same input.

## Fixed

- **Short captures unpack again.** The 0.12.1 guard in `DsfWriter::finish`
  required a full padded 4 KiB block of buffered audio even when only part of it
  carried audio, so any archive built from a frame smaller than a DSF block
  failed to unpack:

  ```
  DSF writer is short on channel 0: 512 bytes buffered, 4096 needed
  ```

  A 512-byte capture (4096 bits) is one legal DSF block; only its first 512
  bytes are audio and the rest is the specification's zero padding. The guard
  now requires `bits.div_ceil(8)` minus the bytes already written, with
  saturating subtraction so a final block flushed early by `push_frame` cannot
  underflow. Two regression tests cover it: one at the writer, one through
  `from_dsf` → `encode_fir` → decode.

- **`ldsa audit` cannot underflow its frame display.** The ok count is now
  `saturating_sub(bad)`.

## Cleanup

- Removed the unreachable `--threads` checks left in the `convert` and `pack`
  argument arms after 0.13.0 made the flag an unknown option.
- `docs/TESTING.md` reports 113 passed, 1 ignored.
- `docs/ARCHITECTURE.md` names `format::validate` and describes
  `ldsa_core::stream` and the threaded reader in `ldsa-fast`.

## Compatibility

- Archives: unchanged, revision 2.
- API: no signature changes; `DsfWriter::finish` accepts strictly more input
  than 0.12.1/0.13.0 did, and still refuses a stream that ends before its
  declared length.
