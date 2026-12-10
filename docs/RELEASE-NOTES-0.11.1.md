# LDSA 0.11.1 — release notes

Patch release. The wire stays at revision 2; every 0.11.0 container remains
readable and every 0.11.1 container is readable by 0.11.0. This release is an
integrity and robustness fix for the reader, the streaming writers and the CLI.

## Reader and integrity

- **Layout tiling is now enforced.** The first frame must start at the data
  offset, each frame must end where the next begins, and a zero-frame archive
  may not contain an unindexed region. Previously arbitrary bytes could be
  smuggled before frame 0 and still pass `ldsa audit` as `CLEAN`.
- **Reserved bytes are rejected.** The `LEND` reserved word (outside its CRC),
  the `PRIO` reserved byte and the `HASH` flags byte must be zero.
- **32-bit offsets are checked.** DSDIFF/DSF chunk sizes, frame offsets, hash
  pointers and CLI index spans no longer truncate on 32-bit targets.

## Encoding

- **Streaming DSF ingest records the declared bit count.** A DSF whose block
  size does not divide the frame size could previously hash padding and write a
  `total_bits_per_channel` larger than the master, producing a `HASH` that
  disagreed with the audio.
- **Streaming and in-memory k=8 selection agree.** The frame index is now
  charged against the raw candidate, preserving byte-for-byte parity and the
  0% expansion cap.
- **Encoder bounds are validated up front.** `frame_bytes` above 65,536,
  channels above 8, out-of-order frame indices and a 65th extension chunk are
  rejected instead of producing an unreadable file.
- **The runtime-k codec refuses payloads it cannot represent** instead of
  writing a zero length prefix and decoding silent garbage.

## CLI

- `unpack`, `convert` and `pack` write a unique temp file, refuse input/output
  aliasing, and leave an existing output untouched when the operation fails.
- `unpack --dff` preserves the `ID3 ` tag.
- `info` reads only the header and extension block instead of the whole file.
- Invalid `--frame-bytes` values and unknown options are errors.
- `info --json` escapes control characters.

## Packaging

- `ldsa-core` 0.11.1, `ldsa-cli` 0.11.1 and `ldsa-fast` 0.11.1 are published in
  that order; `ldsa-core` first because both others depend on it.
- No data migration is needed. 0.11.0 archives decode identically.
