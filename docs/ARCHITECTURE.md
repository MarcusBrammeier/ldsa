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

## The reader — `crates/ldsa-core/src/frame.rs`

This is the single framing implementation.

- `FrameLayout` validates the index, the frame area, and the extension/footer
  boundary once. `Fixed` is a stride; `Indexed` is an offset table.
- `FrameReader<R: Read + Seek>` reads a header, checks the header CRC, checks
  the body bound, reads the body, checks the payload CRC, and decodes the
  channel blobs into a reusable `Frame`.
- `next_into(&mut Frame)` is the audio-thread form: after buffers have grown it
  does not allocate. `next()` is the allocating convenience form used by the
  whole-file decoders.
- A frame error consumes that frame number but the reader stays at the next
  offset. `decode` propagates the error; `decode_frames` records `None`; the
  player maps it to its own `Err(())`.
- Whole-file footer hashing is deliberately **not** in the reader. `open` on a
  streaming player checks the footer structurally in O(1); `verify_footer` is
  an explicit whole-file operation.

## Reference layers

`crates/ldsa-core` owns the format, frame reader, scalar codec, FIR codec, DSF
and DSDIFF adapters, LDSAM reader/writer and canonical hash. It is complete for
the container and deliberately scalar: no accelerated predictor, parallel
encode, editor or player integration is part of this crate.

The crate also writes **LDSA-RAW**, the uncompressed profile: the same
superblock and frames with `PAYLOAD_CODEC` clear. `ldsa convert` and `ldsa pack
--raw` produce it, so an archival workflow keeps the framing, per-frame CRC and
canonical `HASH` without the range coder.

The separate `ldsa-fast` crate sits on top and adds nothing to the wire: AVX2
and NEON FIR kernels, a parallel streaming writer, and the threaded
`audit`/`unpack` reader that used to live here. Encoder frames are assembled
through `format::frame_image`, so they write the same bytes as the scalar path;
the reader shares `stream::plan_file` and `frame::decode_frame_image_into` with
this crate. It is
GPL-3.0-only and separate from the core precisely so the core never inherits
that licence.

## Error policy

- A layout error is fatal for the file.
- A frame error is recoverable by the caller: conceal it or abort.
- A writer error is fatal before any destination is replaced.
- An unknown flag, tier, major, or future minor is refused; it is never
  guessed. This build writes wire revision 2 and reads 1..=2; the revision byte
  picks the superblock CRC span, so a revision-1 file is never reinterpreted.

## What belongs where

- A new codec belongs in `codec.rs`; a new frame field belongs in the wire
  layout and in `frame.rs`, never in a player.
- A new container feature gets a flag and a refusal path before it gets a
  reader fallback.
- A player may model DACs, clocks and wire formats; it may not reinterpret
  container bytes.