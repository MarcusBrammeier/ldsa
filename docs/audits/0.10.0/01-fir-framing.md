# FIR mode cannot encode incompressible audio at any legal frame size

**Labels:** `bug` `critical` `wire-format`
**Status:** fixed in `6490a75`, released in 0.10.0
**Affects:** 0.9.0 (core and `ldsa-fast`)
**Supersedes drafts:** CRIT-01, CRIT-02, ldsa-fast #15

## What

A FIR channel is framed as `tag u8`, `length`, `data`. Three things were wrong at
once:

1. `FLAG_BLOB_LEN32` is meant to widen `length` from `u16` to `u32`. The flag was
   computed and set, but **no u32 writer existed** — all three emit sites used
   `(len as u16).to_le_bytes()`. A 65,536-byte channel truncated to 0.
2. `parse_frame_header` capped a frame body at
   `payload_bytes * channels + prefix * channels` and **omitted the tag byte**,
   so the cap was one byte per channel short. Any verbatim channel exceeded it.
3. The decoder therefore could not accept what the encoder produced, and the
   encoder could not produce what the decoder accepted, for the whole verbatim
   branch.

So the "smallest of verbatim / k=8 / FIR" choice the spec describes was
unimplementable at its lower bound: incompressible material had no legal
encoding in FIR mode.

## Impact

- `ldsa pack` fails loudly and writes nothing (`exit 1`). That is the good case.
- `ldsa-fast` **writes the corrupt file, prints a byte count, and exits 0.** Ten
  of eleven frames were undecodable in the reproduction below.

## Reproduction

Synthesise 2 ch / DSD64 with deterministic PRNG noise, then:

```sh
ldsa pack noise.dsf out.ldsa --frame-bytes 65536
# ldsa: frame 0: written image does not decode: verbatim fir channel is 0 bytes, expected 65536

ldsa pack noise.dsf out.ldsa --frame-bytes 32768
# ldsa: frame 0: written image does not decode: stored payload length 65542 exceeds its 65540-byte cap

ldsa-fast noise.dsf out.ldsa          # exit 0
ldsa audit out.ldsa
# frames 1 ok, 10 bad — verdict FAILED
```

4 KiB through 32 KiB fail on the cap; 64 KiB fails on the truncation.

## Fix

- `format::push_channel_len` is the single writer for the prefix, checked, and
  emits `u32` when `wide`.
- `FLAG_BLOB_LEN32` is set exactly when `payload_bytes + 3 > 65535`.
- `parse_frame_header` takes `fir: bool` and adds one tag byte per channel to the
  cap.
- `decode_frame_body` reads the width the flag names instead of assuming.
- `ldsa-fast` calls the same writer; a parity test asserts its bytes equal the
  scalar encoder's for incompressible input at 4 KiB and 64 KiB.

Tests: `crates/ldsa-core/tests/regressions.rs`
(`fir_round_trips_incompressible_channels_at_every_legal_frame_size`,
`blob_len32_is_set_exactly_when_a_channel_cannot_fit_a_u16`) and
`crates/ldsa-fast/tests/container.rs`
(`fast_and_core_produce_identical_bytes_for_incompressible_frames`).
