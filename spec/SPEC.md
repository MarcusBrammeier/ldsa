# LDSA container — 0.17.0

**Status: 0.17.0 (2026-12-11). Wire revision 2.** Revision 1 was the first
public wire revision. Revision 2 widens the superblock CRC to cover bytes
60..64 and widens the outer FIR channel length at 65,536-byte frames from u16
to u32. Revision 1 archives remain readable: the reader gates that widened
length on the revision the file declares, not on `FLAG_BLOB_LEN32` alone. The
wire is measured on real DSD material
and pinned by committed conformance vectors (`tests/vectors/`,
`crates/ldsa-core/tests/conformance.rs`), but the format is **not frozen**: a
measured win may change framing in a later revision before 1.0. Two rules hold
anyway — an existing revision is never reinterpreted, and every change bumps the
revision.

The conformance criterion is executable: a decoder reproduces `base.dsf` from
the committed audio containers, accepts the DSDIFF and LDSAM golden vectors, and
rejects the listed hostile variants.

**Naming.** The audio format is **LDSA** (Leviathan Delta-Sigma Audio), extension
`.ldsa`, magic `LDSA`. **LDSAM** is the optional metadata companion, extension
`.ldsam`, magic `LDSM` (the token predates the name and is not an abbreviation
of it); see §LDSAM. No other extension belongs to this project.

**Licensing.** The specification text is licensed under **CC BY 4.0**
(`LICENSE-SPEC`); attribution: "LDSA specification, Copyright (c) 2026 Marcus
Brammeier, CC BY 4.0." Reference code is **MIT OR Apache-2.0**, the accelerated
encoder is **GPL-3.0-only** (commercial licensing available in the separate
`ldsa-fast` project), and the conformance vectors are **CC0 1.0**
(`tests/vectors/LICENSE`). See `NOTICE`.

**Patents.** No patent application has been filed on any part of this format,
and the author is not aware of any patent that reads on it. To the extent that
any patent right is held by the author and is necessarily infringed by a
conformant implementation of this specification, the author will not assert it
against that implementation.

This non-assertion is conditional and narrow: it covers only implementations of
the wire specification in this document — not any separate tool or component
distributed outside it — and it
terminates, for a given party and without notice, if that party asserts a patent
claim against the author or against another implementation of this
specification. It is not a licence to any third party's patents.

**Ingest.** The reference implementation reads Sony DSF (`.dsf`) and DSDIFF
(`.dff`). DSF stores blocks per channel and is LSB-first for 1-bit data; DSDIFF
stores byte-interleaved, MSB-first data. Both become the same LDSA frame model
with the `bit_order` field recording the source order. DST-compressed DSDIFF
and unknown DSDIFF compression types are rejected rather than decoded
speculatively. The container itself is source-agnostic.

All integers are little-endian.

## Superblock (64 bytes, at offset 0)

| bytes | field | notes |
|---|---|---|
| 0..4 | magic | `LDSA` |
| 4..6 | version major | `0` |
| 6..8 | version minor | `2` is what this build writes; readers accept `1..=2`. A file keeps the CRC span of the revision it declares (see `48..52`). |
| 8..12 | flags | see below |
| 12..16 | sample_rate_hz | u32, the 1-bit rate |
| 16 | channels | u8 |
| 17 | bit_order | 0 = LSB-first (DSF order), 1 = MSB-first |
| 18 | tier | 0 = binary PDM |
| 19 | channel_layout | `0` unspecified, `1` mono, `2` stereo, `3` 3ch, `4` quad, `5` 4ch, `6` 5ch, `7` 5.1. A nonzero value must agree with `channels` (`4` and `5` both mean four channels). Zero is used when the count is unambiguous. |
| 20..24 | payload_bytes | per channel, per frame |
| 24..32 | frame_count | u64 |
| 32..40 | total_bits_per_channel | u64 |
| 40..48 | index_offset | u64, 0 when the file carries no index |
| 48..52 | CRC-32C | revision 1: over `[0..48] ++ [52..60]`. Revision 2: over `[0..48] ++ [52..64]`, which authenticates the reserved bytes and `context_k`. The span is chosen by the file's own `version minor`, so a published revision is never reinterpreted. |
| 52..60 | extension pointer | absolute offset of the trailing `EXTB` block, 0 when none |
| 60..63 | reserved | 0 |
| 63 | context_k | `0` = no explicit depth (k=8 when no `PRIO` table is present); `8..=20` = explicit and must match `PRIO.k` when a table is present. Any nonzero value without a `PRIO` table is an error. |


**Revision immutability.** Once a revision is published, its bytes are
decode-stable: a decoder must never need a different interpretation of a byte
already written. Any framing change — sync words, interleaved entropy streams,
a superframe mode — is a new revision before 1.0.

`context_k` records the range-coder context depth so a decoder knows it before
touching a frame. It is deliberately redundant with `PRIO.k`: a mismatch is an
error, and any nonzero value without a `PRIO` table is an error. `0` is the
unrecorded form for k=8 files.

`payload_bytes` is a writer policy, not a format constant. Writers in this
project use a multiple of 4,096 and at most 65,536; readers must accept any
value in `1..=65,536`. The DSF adapter
always emits 4,096-byte blocks per channel regardless of the frame size. The
`archive` writer uses 65,536 bytes - the cap - at every rate (186 ms at DSD64,
93 ms at DSD128, 46 ms at DSD256, 23 ms at DSD512, 11.6 ms at DSD1024), which
measured 1.05-2.34% smaller than the 23 ms ladder (8192/16384/32768 bytes) on
real library tracks, with no decode cost. A smaller frame is a legitimate writer choice when
edit or concealment granularity matters more than bytes: `--frame-bytes 8192`
selects that granularity. A frame may hold several DSF blocks: DSF block `b` is frame `b/M`,
sub-block `b%M`, where `M = payload_bytes / 4096`.

A **reader must refuse** a header with `payload_bytes` outside `1..=65536` or
more than 8 channels. Those two fields multiply into the size of the buffer a
frame asks for, and a compressed frame may carry a one-byte blob: without the
cap a 200-byte file can demand gigabytes.

`channel_layout` is a speaker layout, not a second channel count. The DSF
adapter maps DSF `channel_type` 1..7 to this byte, storing it only when the
channel count cannot imply the layout (the 4ch type-5 case); `to_dsf` restores
the stored value or the count-based default. A DSF round-trip through LDSA
therefore preserves quad vs four-channel and 5ch vs 5.1.

Flags: bit 0 `PAYLOAD_CODEC` (frames are range-coded and variable length),
bit 1 `FAST_START` (index sits at offset 64 instead of the tail),
bit 2 `FOOTER` (a `LEND` block ends the file),
bit 3 `EXTENSIONS` (an `EXTB` block exists at the pointer),
bit 4 `PRIORS` (the frames were coded with the `PRIO` table in that block),
bit 5 `BLOB_LEN32` (each channel blob carries a u32 length instead of u16;
required once `payload_bytes + 3 > 65,535` — that is, at 65,533 and above,
which includes the default 65,536-byte frame — and meaningless without
`PAYLOAD_CODEC` — a file with no blobs must not set it),
bit 6 `FIR` (every coded frame body is `tag + length + data` per channel, and
no `PRIO` chunk is present — the model travels inside each frame).
Bits 7..31 reserved, must be 0; a reader refuses a file with any set.

A **writer** derives these bits from the bytes it is about to emit, never from
the source file it decoded: a plain re-encode of a footer file must not claim
`FOOTER`, and a raw re-encode of a wide compressed file must not claim
`BLOB_LEN32`. `encode_core` builds the flags from zero for exactly this reason.

The CRC cannot cover a prefix that includes itself, which is why the widened
form hashes the two spans either side of bytes 48..52.

## Frames

Frame header is `20 + 4 × channels` bytes, rounded up to a multiple of 32:

| bytes | field |
|---|---|
| 0..4 | `LFRM` |
| 4..8 | frame index |
| 8..12 | stored payload length (sum of channel blobs) |
| 12..16 | CRC-32C of the stored payload |
| 16..20 | CRC-32C of `[0..16] ++ disparity bytes` |
| 20 + 4c .. 24 + 4c | `entry_disparity[c]`, i32 |

The header is zero-padded to the next multiple of 32 bytes. The padding bytes
are not covered by either CRC; a writer must emit zeroes and a reader ignores
them.

`entry_disparity` is the running DC disparity at the first bit of the frame,
not a per-frame count. It is informational in v1: producers carry it with
`i32` wrapping, and a consumer must not use a mismatch as a substitute for
recounting the payload. An `i64` or frame-local field would be a v2 layout
change, not a v1 reinterpretation. `audit` reports the maximum `|D|` and flags
a file outside the `fs/20` bound.

Payloads follow, channel-major within the frame. Uncompressed: `payload_bytes`
per channel. Compressed: each channel is a blob of `length` + body, where
`length` is u16 normally and u32 when `BLOB_LEN32` is set. A body as long as
`payload_bytes` is verbatim, so the stored body is at most `payload_bytes +
prefix` per channel; the decoded payload never exceeds `payload_bytes`. A
length of 0 with a non-empty payload is invalid, and a length greater than
`payload_bytes` is invalid.

**When a producer must set `BLOB_LEN32`.** A FIR channel is
`tag u8 + length + data`, so the largest length it can describe is
`1 + 2 + payload_bytes` with a u16. A producer MUST set `BLOB_LEN32` whenever
`payload_bytes + 3 > 65,535` — that is, at 65,533 and above, which includes the
default 65,536-byte frame. A reader MUST use the width the flag names and MUST
NOT infer it from the length it just read. Revision 1 of this text did not say
this, and the reference encoder emitted a u16 prefix into a frame whose
superblock declared `BLOB_LEN32`, writing length 0 for a 65,536-byte channel.

## LDSA-RAW (uncompressed profile)

LDSA-RAW is the same frame model with compression disabled. It is a **writer
profile, not a second wire**:

- `PAYLOAD_CODEC` is clear, or — if the writer uses blobs — every per-channel
  codec tag is `0` (verbatim);
- no `PRIO` chunk and no FIR model;
- each channel carries exactly `payload_bytes` bytes; `BLOB_LEN32` applies only
  when the header form needs it;
- frame CRC, `entry_disparity`, index, footer and `HASH` are unchanged.

`ldsa pack --raw` writes this profile. A reader that decodes plain frames
already decodes LDSA-RAW; no new parser branch is required. The profile exists
so an archival workflow keeps modern framing, per-frame CRC and a canonical hash
without the range coder — and so the public converter can round-trip a file
without shipping the compressed encoder.

A file may mix verbatim and coded frames when `PAYLOAD_CODEC` is set; LDSA-RAW
is the specific case where none are coded. Writers that promise LDSA-RAW must
not emit codec tags 1 or 2.

## Bit order

A coded file is walked chronologically in the order named by `bit_order`:
`bit_order = 0` (DSF) means bit 0 of each byte is the earliest bit in time, so
every byte is reversed before it meets the model and reversed back on output;
`bit_order = 1` walks MSB-first as before. The transformation is its own
inverse, so a decoder needs no separate table.

The field is written only when the file is coded — a verbatim frame stores the
source bytes and order cannot matter. A reader uses `bit_order` exactly as
written; there is no legacy fallback.


## Tagged bodies (`FLAG_FIR`)

Each channel is `tag u8`, `length u16/u32`, then `data`:

| tag | `data` |
|---|---|
| 0 | the raw payload for this channel (`length = payload_bytes`) |
| 1 | a k=8 coded stream, itself wrapped with the same `u16`/`u32` length prefix used by a non-FIR channel body |
| 2 | an 82-byte FIR model followed by the residual stream |

The encoder picks the smallest of the three per channel per frame, so a FIR file
falls back cleanly where prediction loses. A FIR file must not set `PRIORS`.

### FIR model (82 bytes)

| bytes | field |
|---|---|
| 0..64 | 64 weights `w1..w64`, `i8` two's complement; `w1` multiplies the most recent bit |
| 64..66 | `bin_scale`, u16 LE, must be ≥ 1 |
| 66..82 | 16 probability bytes, each must be ≥ 1 (zero would give a zero-width interval) |

With `hist` a 64-bit register whose bit 0 is the most recent decoded bit and
`x_i = +1` when that bit is 0, `−1` when it is 1:

```
pred      = Σ_{i=1..64} w_i · x_i        // integer, |pred| ≤ 8192
bin       = min((|pred| · bin_scale) >> 16, 15)
predicted = 0 if pred >= 0 else 1        // a tie predicts bit 0, never bit 1
residual  = bit ^ predicted

The predicted symbol is the *bit*, not a boolean: pred >= 0 means "the next bit
is 0", because a payload bit 0 means +1 in the ±1 domain the predictor works in.
Writing `predicted = (pred >= 0)` as a bool yields 1 and inverts every residual.
p0        = probs[bin] << 3              // 8..2040 on the coder's 2048 scale
```

`p0` is P(residual = 0). The stream is the residual bits in chronological order,
coded as in §Codec with that `p0`; the decoder emits `bit = residual ^ predicted`
and shifts it into `hist`. `hist` starts at `0x5555_5555_5555_5555` (alternating
bits, i.e. 0.0 DC in ±1 space) and is reset at **every** frame — no state crosses
a boundary, which is what keeps O(1) seek and concealment sound. Predictions must
use already-decoded bits only; the model is in the frame, never refitted by the
decoder.

## Codec

Every coded stream uses one binary range coder; `k = 8` and `PRIO` differ only in
the probability table in front of it.

**State.** Encoder `range = 0xFFFF_FFFF`, `low = 0`, `cache = 0`,
`cache_size = 1`. Decoder `range = 0xFFFF_FFFF`, and `code` = the first **five**
bytes of the stream read big-endian — five because the encoder's first emitted
byte is the carry-cache dummy.

**One bit.** With `p0` the probability that the bit is 0, an 11-bit integer in
`1..=2047`:

```
bound = (range >> 11) * p0
bit 0:  range = bound
bit 1:  low += bound ; range -= bound            (encoder)
        code -= bound ; range -= bound           (decoder, when code >= bound)
```

The lower subrange is bit 0; storing P(1) produces an expanding coder.

**Renormalisation.** While `range < (1 << 24)`: `range <<= 8`, the encoder emits
a byte through the LZMA carry cache, and the decoder does
`code = (code << 8) | next()`. `next()` returns the next stream byte, and
**zero** once the stream is exhausted: past the end the coder pads with zeros
rather than failing. Integrity comes from the frame CRC and the footer, never
from the coder.

**Flush.** The encoder runs the carry-cache shift five times at the end.

**`k = 8` model.** `ctx` starts at 0 and becomes `((ctx << 1) | bit) & 0xFF`
after each bit, so the most recent bit is in bit 0. `p[256]` are `u16`,
initialised to 32768 and reset every frame. The coder probability is
`(p >> 5).clamp(1, 2047)`. After coding bit `b`, with `SHIFT = 4`:
`p += ((65535 - p) >> SHIFT)` for `b = 0`, `p -= p >> SHIFT` for `b = 1`. `p` is
P(0).

**`PRIO`.** Same coder, but the running state is the stored byte, not a u16.
`k` (8..=20) comes from the table, which stores one byte per context. Before
each bit, widen the byte: `w = p[ctx] * 257`, and code with
`(w >> 5).clamp(1, 2047)`. The chunk's table bytes are `1..=254`, never 0 or
255; the adapting copy may reach 0 or 255 at runtime, and the `.clamp` is what
keeps the coder interval non-zero. After the bit, store
`p[ctx] = (bump(w, bit) >> 8) as u8`, where `bump` is the u16 update defined for
k=8. The byte therefore moves in steps of 256/65536; it is not the
full-precision u16 state. A clean-room encoder must reproduce this truncation,
not a u16 update, or it diverges after the second bit. `mode = 0` copies the
table once per file, `mode = 1` copies it before each frame and adapts it
within that frame.

A decoder written only from this section reproduces every coded payload; the
conformance vectors check it against a real encoder.

### Integrity primitives

Both checksums are specified by parameter, not by name alone, because several
variants share a name:

```
CRC-32C (Castagnoli)   width 32, poly 0x1EDC6F41, reflected poly 0x82F63B78,
                       init 0xFFFFFFFF, refin/refout true, xorout 0xFFFFFFFF.
CRC-64/XZ              width 64, poly 0x42F0E1EBA9EA3693, reflected
                       0xC96C5795D7870F42, init 0xFFFFFFFFFFFFFFFF,
                       refin/refout true, xorout 0xFFFFFFFFFFFFFFFF.
```

`crc32c` covers the span named in the field's row; `crc64` covers every byte
after the superblock and before the footer. `HASH` is SHA-256 over the decoded
master bits, MSB-first within each byte, truncated to exactly
`total_bits_per_channel`.

### Extension chunk count

An `EXTB` block declares `count` and is capped by size at 16 MiB + 4 KiB. Readers
also cap `count` at 64: a 16 MiB block of empty chunks is otherwise tens of
millions of iterator steps from a reader that only bounds bytes.

## Index

`frame_count` × u64 absolute offsets. Default: after the last frame, at
`index_offset`. `FAST_START`: at offset 64, frames begin at `64 + 8 ×
frame_count`, and `index_offset = 64`. Readers follow `index_offset` only.
In the default layout the index must end exactly at the extension block,
footer or EOF; unaccounted bytes after it are a structural error, not padding.
Frame bodies may not overlap, and the last frame must end at the same boundary.

## Footer (optional, 32 bytes at end of file)

`LEND`, `frame_count` u64, `total_bits_per_channel` u64, CRC-64/XZ of
`[64 .. len-32]`, 4 reserved bytes. Archival readers (`decode`,
`decode_frames`, `verify`, `audit`, `pack`, `archive`) verify it when
`FLAG_FOOTER` is set and reject a mismatch. It exists because per-frame CRCs
cannot detect a file truncated on a frame boundary whose header count was
trimmed to match. A streaming player opening a file does an O(1) check of the
last 32 bytes (magic, frame count) and defers the whole-stream CRC to an
explicit `verify_footer()` or an end-of-playback pass; reading and hashing a
2 GB file inside `open()` would defeat `FAST_START`.

## Extension block

A trailing block, after the frames (and after the index when it is at the tail)
and before the `LEND` footer when one is present. Pointed at by superblock
`52..60`; `EXTENSIONS` says the pointer is live. Trailing placement moves
nothing, so `FAST_START` still promises frames at offset 64; the cost is one
seek at open.

```
EXTB
u32   count                  number of chunks
u32   crc32c(chunk area)     over every chunk, footer excluded
chunk[count]
```

Each chunk is `fourcc[4]`, `u64 len`, `len` payload bytes. Unknown FOURCCs are
skipped; a duplicate FOURCC is an error; a chunk that runs past the block is an
error; the block is capped at 16 MiB + 4 KiB. The earlier 1 MiB + 4 KiB limit
was sized for a k=20 table and rejected real cover art (a 3.87 MB ID3v2 tag on
one library track); readers must accept up to the current cap, and a writer must
refuse rather than emit a block past it.

`HASH` (skippable): canonical decoded-audio digest. Payload is 34 bytes:
`algo_id u8` (1 = SHA-256), `flags u8` (0), then the 32-byte digest. The digest
is over the *decoded master bits*, not the container:

- one byte per channel, interleaved `[ch0[0], ch1[0], ch0[1], ch1[1], …]`;
- each byte holds eight chronological bits MSB-first (a source with `bit_order`
  0 is reversed per byte);
- only `total_bits_per_channel` bits are hashed; if that is not a byte multiple,
  the final byte keeps its used high bits and zeroes the rest.

The rule is invariant across codec (v1/FIR), `payload_bytes`, and source bit
order, so it proves a repack, a frame-size change, or a retag still decodes to
the same master. Writers emit it when they can; readers must skip it cleanly
when unknown. Integrity pass/fail comes from CRCs, index, tail and this digest;
bitstream-health heuristics are warnings unless `audit --strict-signal` is given.

`ID3 ` (skippable): source tag. The FourCC is exactly four bytes, `ID3` followed
by a space. The payload is an opaque ID3v2 tag copied byte for byte from the
source container. It is not covered by the canonical `HASH` and does not affect
conformance; a reader that does not know it skips it. A writer must not invent
or rewrite the tag; it carries the source bytes unchanged.

Private chunks (not specified): a writer may attach extension chunks whose
FourCC is not defined here; readers must skip them as opaque bytes. Private
chunks are outside this specification and confer no interoperability guarantee.

`PRIO` (warm priors), version 1:

```
version  u8    = 1
k        u8    8..=20
mode     u8    0 = static, 1 = adapting (private table copy per frame)
reserved u8    = 0
table    u8[1 << k]    p0 scaled 1..=254
```

`PRIO` version 2 stores the same table deflated:

```
version  u8    = 2
k        u8    8..=20
mode     u8    0 = static, 1 = adapting
reserved u8    = 0
body     u8[]  the table, coded with the same range coder in *adapting* mode
               (mode = 1 semantics: the model is copied before the chunk and
               updated within it) against a flat prior of table byte 128 in
               every context, so p0_16 = 128 · 257 = 32896 and the coder
               probability is 32896 >> 5 = 1028 on the 2048 scale. It is not
               1024: a clean-room encoder that starts at exactly 0.5 produces
               different bytes. The usual length prefix and verbatim fallback
               apply, and the prefix width comes from the expanded size.
```

The adapting coder uses the `PRIO` u8 update above: widen the stored byte to
`w = p * 257`, code with `(w >> 5).clamp(1, 2047)`, then store
`(bump(w, bit) >> 8) as u8`. It is not the k=8 u16 state, and a clean-room
decoder that keeps full precision will diverge.

Version 2 was introduced in revision 1 and is valid in revision 1 and later. A
file that declares a lower revision is rejected before its chunks are read. The
reader expands the body to exactly `1 << k` bytes and then
applies every check version 1 gets: length, range `1..=254`, and the superblock
CRC range (which already covers the pointer, so a deflated table cannot be
swapped in without a second check). The prefix width is chosen by the *expanded*
size — a 32-bit prefix for `k >= 16` — so the reader derives it from `k` alone
and does not trust a length in the stream.

Deflation is a storage form, never a semantic difference: the payload is coded
with the expanded table either way, so a version-1 and a version-2 file with the
same `k`, `mode` and table decode to identical bits and differ only in their
table bytes.

`p0_16 = table[i] * 257`. The table is **not a hint**: the coder produced the
payload with it, so a wrong table decodes to different bits that still pass the
frame CRC. `PRIORS` must be set exactly when a `PRIO` chunk is present, and a
disagreement in either direction is an error, never a fallback.

### `ORIG` chunk (skippable): provenance tag

`ORIG` is tag-class data, like `ID3 `. It is not covered by the canonical `HASH`
and it does not affect conformance; a reader that does not know it skips it.
The body is UTF-8 JSON, schema `orig/1`. Writers emit the required keys in this
order: `origin`, `confidence`, `tool`, `target_rate_hz`; `tool` is an object
with `name` and `version`. Readers parse by key, not by position, and ignore
unknown keys. Required values are `origin` (`native_1bit` / `pcm_upscaled` /
`synthetic`), `confidence` (`verified` / `asserted`), and `target_rate_hz`.
This revision defines the chunk; `genvec` writes the golden-vector instance.

The distinction that matters: `ORIG` is a **writer's claim**, not detection. A
converter that creates DSD from PCM SHOULD stamp
`origin: "pcm_upscaled"` and `confidence: "verified"`; a tool that merely carries
an existing tag forward stamps `asserted`. No reader may present an `ORIG` value
as proof that a file is or is not native DSD. Analysis that infers origin from
the signal is not part of this format.

## LDSAM sidecar (separate file)

LDSAM (`.ldsam`; magic `LDSM`) is an optional companion file for an
existing `.dsf` or `.ldsa` file, carried without touching or rewriting that
file. It holds **LDSA-function metadata only** — processing and enhancement
parameters, provenance, and an integrity pointer — and it is **not** an audio
container (never parse it as one) and **not** an album-metadata container.
Title, artist, album and artwork belong to the audio container's ID3 tag; a
sidecar carrying them is out of spec.

**Status:** the format definition and its reader/writer are part of the FOSS
core (`ldsa_core::ldsam`). The golden vector `tests/vectors/base.ldsam` targets
`base.dsf` and is checked by the conformance suite. An application's library
database — which files it indexes, which enhancements it records, when it
applies them — is an application feature and is not specified here. A file
without an LDSAM is always valid.

Header (68 bytes):

```
0..4    magic "LDSM"
4..6    version u16 = 3 (versions 1 and 2 remain readable)
6..8    flags u16 = 0
8..12   header_len u32 = 68
12..16  chunk_count u32
16..48  target_sha256[32]      canonical HASH of the decoded audio bits
48..56  target_bits_per_channel u64
56..60  target_rate_hz u32
60      target_channels u8
61..64  reserved[3] = 0
64..68  CRC-32C over [0..64]
chunk[chunk_count]             fourcc[4], u64 len, u32 body_crc32c, payload
                               (version 3; version 2 covers the payload only;
                               version 1 chunks omit the CRC)
```

Version 2 added a per-chunk CRC-32C over the chunk payload. Version 3 widens
that CRC to cover the chunk header as well — `fourcc[4] || len_le[8] ||
payload[len]` — so a flipped fourcc or length cannot silently rename, truncate
or hide a chunk. Version 1 sidecars carry no chunk CRC and remain readable, as
do version 2 sidecars with their payload-only CRC; writers emit version 3. The
header CRC is unchanged. A chunk CRC mismatch is an error, never a skipped
chunk. Chunk bodies are otherwise bounded and de-duplicated as before.

The sidecar is stale, not corrupt, when the target's canonical hash or bit count
does not match. A player MAY use an `LDSAM` when present and MUST ignore it when
stale. Deleting an `LDSAM` loses metadata and fast indexing; it never loses audio.
`ORIG`, `TAGS`, `CUES` and `LOUD` are the initial chunk types; all are
optional and all payloads are UTF-8:

- `TAGS`: semicolon-separated `key=value` pairs. Keys are lowercase ASCII.
  `title`, `artist`, `album` and `artwork` are reserved for the container's ID3
  tag and must not appear here.
- `CUES`: JSON array of objects `{"frame": u64, "label": string}`; `label` is
  optional.
- `LOUD`: JSON object with numeric `integrated_lufs`, `true_peak_dbtp` and
  `range_lu`.
- `ORIG`: the `orig/1` JSON object defined above.

A reader that does not know a chunk skips it. A writer must not create an
`LDSAM` for a file it cannot hash.

## Conformance vectors

`tests/vectors/` holds `base.dsf` (2 ch, 2,822,400 Hz, four 4096-byte frames,
`bit_order` 0) plus the current-wire containers: `raw.ldsa` (uncompressed),
`archive-k16.ldsa` (PRIO k=16, `context_k` 16), `fir.ldsa`, and tagged variants
of the last two. `base.dff` is the DSDIFF source for `dff.ldsa`; `base.ldsam` is
the LDSAM golden vector. Every container listed above decodes, frame for frame,
to `base.dsf`'s payload; the multi-channel, tail-bit and pattern fixtures decode
to their own sources, as `tests/vectors/README.md` records. `SHA256SUMS` pins the
exact bytes of every file and
`crates/ldsa-core/tests/conformance.rs` enforces the decode equality. The
regeneration tool ships with the reference implementation.

A decoder is conformant when it reproduces `base.dsf` from every committed audio
container and rejects: a FIR model shorter than 82 bytes, `bin_scale = 0`, and
any zero probability byte. Backward compatibility is pinned separately by
`crates/ldsa-core/tests/fixtures/rev1-fir-64k.ldsa`, a real one-frame v0.9.0
archive that must keep decoding.

## Reserved (not in the current candidate)

- INFO block in front, release manifest, signatures: post-freeze work that will
  add flag bits, never repurpose existing bytes.
- An `SIG ` extension chunk over `ORIG` + canonical `HASH` (signed provenance)
  is explicitly deferred; `ORIG` v1 is unsigned and `confidence` carries the
  distinction.
- Signal analysis that infers whether a file is native DSD is a separate
  analysis feature, not a container field.

## Invariants

- Untagged, non-fast-start, non-footer output is byte-reproducible: the same
  input and codec produce the same file.
- Every frame decodes independently; a bad frame never affects its neighbours.
- A decoded frame never exceeds `payload_bytes` per channel, so a fixed DMA
  buffer cannot overflow; the stored body may add the per-channel length prefix.
