# LDSA — Leviathan Delta-Sigma Audio

[![ci](https://github.com/MarcusBrammeier/ldsa/actions/workflows/ci.yml/badge.svg)](https://github.com/MarcusBrammeier/ldsa/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/ldsa-core.svg)](https://crates.io/crates/ldsa-core)
[![docs.rs](https://docs.rs/ldsa-core/badge.svg)](https://docs.rs/ldsa-core)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-APACHE)

A container and reference codec for **1-bit delta-sigma audio**. LDSA frames a
**DSD bitstream** so it can be verified, indexed, edited and re-wrapped without
re-encoding the audio. It is not a PCM format and it is not a player.

**Status: 0.14.1, wire revision 2.** Revision 2 widens the superblock CRC to
cover bytes 60..64 and widens 64 KiB FIR channel lengths from u16 to u32;
readers still accept revision 1 files, including the real 64 KiB rev-1 fixture,
and verify them with the span they were written with. It
is measured on real DSD material and pinned by committed conformance vectors;
the format is not frozen, and every wire change bumps the revision. Conformance
vectors are in `tests/vectors`; the scalar reference implementation in this
repository is the implementation that ships with 0.14.1.

## Why LDSA?

| | DSF | DSDIFF / DST | WavPack DSD | LDSA |
|---|---|---|---|---|
| per-frame CRC | no | no | block checksum | yes |
| seek index | no | no | yes | yes (coded files) |
| canonical master `HASH` | no | no | no | yes |
| extension chunks | no | limited | APEv2 tags | yes |
| lossless re-wrap | yes | yes | yes | yes |

LDSA is not a smaller DSD codec by itself: it is a frame/verification/index
layer over the 1-bit stream. `ldsa-fast` is the optional accelerated encoder and threaded reader;
its output is byte-identical to the scalar core.

## 1.0 checklist

- [ ] Freeze the current wire revision and stop adding framing changes.
- [ ] Ship an independent clean-room decoder that passes the vector matrix.
- [x] Vector matrix for 64 KiB, footer, fast-start, multi-channel, non-byte
  tails and hostile fixtures.
- [x] Revision-1 compatibility corpus.
- [x] Standalone k=8, `HASH`, `PRIO` v2, non-zero layout and FIR tag 1 vectors.
- [x] [DSD256 reference-corpus benchmark](docs/BENCHMARKS.md#10-file-public-corpus) (10 files).
- [ ] Run the benchmark sweep on ARM64 and on DSD512 material.
- [x] Publish binaries for Linux (x86_64 gnu/musl, ARM64), macOS (arm64/x86_64)
  and Windows x86_64 from the tag-triggered release workflow.

## What is here

- `crates/ldsa-core` — format, frame reader, scalar codec, FIR codec, DSF and
  DSDIFF adapters, LDSAM sidecar reader/writer, canonical hash, SHA-256. No SIMD,
  no thread pool, and **no dependencies outside the Rust standard library**.
- `crates/ldsa-cli` — the `ldsa` command: `info`, `audit`, `convert`, `pack`,
  `unpack`. Also dependency-free, and single-threaded: threaded `audit`/`unpack`
  are part of the accelerated `ldsa-fast` tier.
- `spec/SPEC.md` — the normative wire specification.
- `tests/vectors` — conformance files and `SHA256SUMS`, including a DSDIFF
  source and an LDSAM golden vector.
- `fuzz/` — four `cargo-fuzz` targets over the container, DSF, DSDIFF and LDSAM
  parsers, seeded with the vectors.
- `docs/` — architecture, testing, release notes and the benchmark reference run.

An accelerated encoder and threaded reader is published separately as
[`ldsa-fast`](https://github.com/MarcusBrammeier/ldsa-fast) (GPL-3.0-only,
with a commercial option for closed-source embedding). It is not part of this
repository; the core here is the reference implementation and defines the bytes.

### Accelerated add-on: `ldsa-fast`

- **Separate repository and crate.** `ldsa-fast` is not a workspace member here
  and is not covered by this repository's MIT/Apache-2.0 grant.
- **Different licence structure.** The free build is **GPL-3.0-only**; a
  commercial licence is available for closed-source embedding. See
  [`COMMERCIAL.md`](https://github.com/MarcusBrammeier/ldsa-fast/blob/main/COMMERCIAL.md).
- **Byte-identical output.** It consumes this core, accelerates the encoder, and carries the
  threaded reader; it does not define a second wire format. A file written by `ldsa-fast` is
  byte-identical to `ldsa pack` and decodes with `ldsa-core` alone.
- **Reading never requires it.** The permissive core is the complete decoder;
  `ldsa-fast` is an encoding-speed and threaded-decode product, not a density
  fence.

Container layout, in order:

```text
Superblock (64 B) | Frames (LFRM + body) | Index (u64 offsets) | EXTB | LEND
```

## Build and test

```sh
cargo install ldsa-cli
cargo install ldsa-fast          # the GPL-3.0 accelerated encoder and threaded reader
cargo test --release
cargo build --release
./target/release/ldsa info    tests/vectors/archive-k16.ldsa
./target/release/ldsa audit   tests/vectors/archive-k16.ldsa
./target/release/ldsa convert input.dsf output.ldsa
./target/release/ldsa convert input.dff output.ldsa
./target/release/ldsa pack    input.dsf output.ldsa [--stride N] [--frame-bytes N] [--raw]
./target/release/ldsa unpack  output.ldsa back.dsf [--dff]
./target/release/ldsa info --json tests/vectors/hash.ldsa
```

`ldsa convert` wraps the DSF or DSDIFF payload as LDSA without touching its
bits. Both source adapters stream frame by frame with bounded memory: a DSF
block or one interleaved DSDIFF block at a time, never the whole file. `ldsa
pack` uses the same DSDIFF reader and writes the scalar FIR profile; `--stride`
controls the FIR probability-sampling density.
`ldsa audit` checks every frame CRC, the layout and the canonical `HASH` when
present.

## Format in one paragraph

A file starts with a 64-byte superblock (magic `LDSA`, version, rate, channels,
frame geometry, CRC-32C and an optional extension pointer). Frames are
independent; each has a 32-byte header (64 bytes for 4–8 channels), a header
CRC-32C, a frame CRC-32C, the running DC disparity and a payload that is either
raw or range-coded. Decoding a frame
never needs another frame, so seek is O(1) and a damaged frame can be concealed.
The `HASH` extension hashes the decoded master, one byte per channel,
chronological MSB-first, truncated to the true bit count.

**LDSA-RAW** is the uncompressed profile: the same superblock and frame layout
with `PAYLOAD_CODEC` clear, so any reader decodes it without new code. `ldsa
convert` and `ldsa pack --raw` write it. It trades size for a codec-free path
and keeps the framing, per-frame CRC and canonical `HASH`.

## Benchmarks

A sanitized reference run (aggregate density, throughput and integrity; no
per-file corpus names) is in [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md). The
corpus is private, so per-file results are withheld. `benchmarks/sweep.sh`
reproduces the sweep on a local corpus; see `benchmarks/README.md`. Methodology
discussion: <https://github.com/MarcusBrammeier/ldsa/discussions/1>.

`EncodeConfig` in `ldsa_core::format` is the public tuning surface:
`probs_stride` and `empirical_sigma` are the useful knobs; `batch_cap` bounds a
streaming batch. There are no process-global environment switches.

## Licensing

Reference code is licensed under **MIT OR Apache-2.0** (`LICENSE-MIT`,
`LICENSE-APACHE`). The specification text is **CC BY 4.0** (`LICENSE-SPEC`); the
conformance vectors are **CC0 1.0** (`tests/vectors/LICENSE`). The accelerated
encoder is a separate repository under **GPL-3.0-only** with a commercial
licence for closed-source embedding; nothing GPL is required to build or use the
core. `NOTICE` states the arrangement.

The name LDSA and any associated marks are project identifiers. No trademark
license is granted by the copyright or specification licenses; the terms are in
`TRADEMARK.md`.