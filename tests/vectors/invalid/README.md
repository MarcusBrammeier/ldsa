# Malformed fixtures

These are committed negative inputs for the rejection tests. They are not
conformance vectors: each one must fail to decode.

- `short.ldsa` — shorter than a superblock.
- `bad-magic.ldsa` — valid length, wrong magic.
- `bad-header-crc.ldsa` — one superblock CRC byte flipped.
- `bad-frame-crc.ldsa` — one payload byte flipped; the frame CRC must reject it.
- `truncated.ldsa` — the first 200 bytes of `raw.ldsa`.
- `bad-ldsam-chunk-crc.ldsam` — one LDSAM v3 chunk-body byte flipped (fourcc/len/payload are all covered by the chunk CRC).

`crates/ldsa-core/tests/hostile.rs` loads every file here and requires an error.
