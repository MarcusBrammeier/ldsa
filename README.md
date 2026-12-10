# LDSA — Leviathan Delta-Sigma Audio

[![ci](https://github.com/MarcusBrammeier/ldsa/actions/workflows/ci.yml/badge.svg)](https://github.com/MarcusBrammeier/ldsa/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/ldsa-core.svg)](https://crates.io/crates/ldsa-core)
[![docs.rs](https://docs.rs/ldsa-core/badge.svg)](https://docs.rs/ldsa-core)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-APACHE)

<img src="docs/assets/hero.png" alt="LDSA — archival DSD codec" width="100%">

**An archival DSD codec and container.** LDSA range-codes a 1-bit DSD stream
with a 64-tap FIR predictor, frames it for verification and O(1) seeking, and
keeps a canonical hash of the decoded master. It is not a PCM format and not a
player.

> **Status: 0.14.1, wire revision 2** — pre-1.0, not frozen. Wire changes always
> bump the revision, and revision-1 archives remain readable.

## Quick start

```sh
cargo install ldsa-cli

ldsa pack   input.dsf output.ldsa
ldsa audit  output.ldsa
ldsa unpack output.ldsa back.dsf

# DSDIFF input, and the uncompressed profile:
ldsa convert input.dff output.ldsa
ldsa pack --raw input.dsf output-raw.ldsa
```

The core is pure Rust standard library, with no external crate dependencies.
`ldsa` itself is single-threaded; the threaded reader and SIMD encoder are the
separate `ldsa-fast` product.

## Why LDSA?

| | DSF | DSDIFF / DST | WavPack DSD | LDSA |
|---|---|---|---|---|
| per-frame CRC | no | no | block checksum | yes |
| O(1) seek index | no | no | yes | yes |
| canonical master `HASH` | no | no | no | yes |
| extension chunks | no | limited | APEv2 tags | yes |
| deterministic across threads | n/a | n/a | output varies slightly | bit-identical |
| verified ingest on padded DSF | no | no | `-v` aborts | passes |
| core dependencies | n/a | n/a | external | zero (pure `std`) |

The measured density is rate-dependent: LDSA is smaller than WavPack `-h` on
DSD64 and six-channel material, while WavPack wins on DSD128 and on the
DSD256-heavy public set. The benchmark section below has the exact split.

## Benchmarks

Reference run: 183 valid files, 57,945 MB; Intel i5-9500, 6 cores / 6 threads;
LDSA 0.14.1, WavPack 5.8.1 `-h`; one file at a time, 6 threads.

| group | files | LDSA ratio | WavPack ratio | LDSA vs WavPack |
|---|---:|---:|---:|---:|
| All | 183 | 1.8521× | 1.8274× | **−1.34%** |
| DSD64 | 88 | 2.0662× | 1.9487× | **−5.69%** |
| DSD128 | 95 | 1.7456× | 1.7628× | +0.98% |
| Six-channel DSD64 | 9 | 2.0439× | 2.0037× | −1.97% |

At 6 threads: encode 63.64 vs 40.68 MB/s (**1.56×**), verify 32.08 vs
21.12 MB/s (**1.52×**), audit 64.80 vs 46.75 MB/s (1.39×), unpack 69.70 vs
48.47 MB/s (1.44×). At 1 thread, encode is 15.39 vs 13.32 MB/s (1.16×). Peak RSS
is 15–20 MB except verify (40.9 MB, which holds source and decoded buffers).
WavPack verify covers 179 of 183 files; it aborts on files with non-zero DSF tail
padding, which LDSA verifies.

Full method, caveats, and the reproducible 10-file public DSD64/DSD128/DSD256
matrix with source URLs and SHA-256 hashes:
[`docs/BENCHMARKS.md`](docs/BENCHMARKS.md). The 183-file library is private, so
only aggregate numbers are published.

## Container layout

```text
Superblock (64 B) | Frames (LFRM + body) | Index (u64 offsets) | EXTB | LEND
```

The superblock carries magic `LDSA`, version, rate, channels, frame geometry,
CRC-32C and an optional extension pointer. Frames are independent; each has a
32-byte header (64 bytes for 4–8 channels), a header CRC-32C, a frame CRC-32C,
the running DC disparity and a raw or range-coded payload. Decoding a frame never
needs another frame, so seek is O(1) and a damaged frame can be concealed. The
`HASH` extension hashes the decoded master, one byte per channel, chronological
MSB-first, truncated to the true bit count.

**LDSA-RAW** is the uncompressed profile: the same superblock and frame layout
with `PAYLOAD_CODEC` clear, so any reader decodes it without new code. It keeps
the framing, per-frame CRC and canonical `HASH`.

## `ldsa` vs `ldsa-fast`

| | `ldsa` (this repo) | `ldsa-fast` |
|---|---|---|
| Licence | MIT OR Apache-2.0 | GPL-3.0-only, commercial option |
| Encoder | scalar FIR | AVX2 / NEON FIR |
| Reader | single-threaded | 1–64 threads |
| Output | reference bytes | byte-identical |
| Dependencies | none outside `std` | depends on `ldsa-core` |
| Reading without it | complete decoder | optional speed-up |

`ldsa-fast` is not a workspace member here and is not covered by this
repository's MIT/Apache-2.0 grant. It consumes this core, accelerates the
encoder, and carries the threaded reader; it does not define a second wire
format. Reading never requires it.

## Repository layout

- `crates/ldsa-core` — format, frame reader, scalar codec, FIR codec, DSF and
  DSDIFF adapters, LDSAM sidecar, canonical hash, SHA-256. No SIMD, no thread
  pool, no external dependencies.
- `crates/ldsa-cli` — the `ldsa` command: `info`, `audit`, `convert`, `pack`,
  `unpack`; dependency-free and single-threaded.
- `spec/SPEC.md` — the normative wire specification.
- `tests/vectors` — conformance files and `SHA256SUMS`.
- `fuzz/` — four `cargo-fuzz` targets over the container, DSF, DSDIFF and LDSAM.
- `docs/` — architecture, testing, release notes and the benchmark reference run.

### Library API

`EncodeConfig` in `ldsa_core::format` is the public tuning surface:
`probs_stride` and `empirical_sigma` are the useful knobs; `batch_cap` bounds a
streaming batch. There are no process-global environment switches.

Build and test from a checkout:

```sh
cargo test --release
cargo build --release
./target/release/ldsa info    tests/vectors/archive-k16.ldsa
./target/release/ldsa audit   tests/vectors/archive-k16.ldsa
```

## 1.0 checklist

- [ ] Freeze the current wire revision and stop adding framing changes.
- [ ] Ship an independent clean-room decoder that passes the vector matrix.
- [x] Vector matrix for 64 KiB, footer, fast-start, multi-channel, non-byte
  tails and hostile fixtures.
- [x] Revision-1 compatibility corpus.
- [x] Standalone k=8, `HASH`, `PRIO` v2, non-zero layout and FIR tag 1 vectors.
- [x] DSD256 reference-corpus benchmark (10 files).
- [ ] Run the benchmark sweep on ARM64 and on DSD512 material.
- [x] Publish binaries for Linux (x86_64 gnu/musl, ARM64), macOS (arm64/x86_64)
  and Windows x86_64 from the tag-triggered release workflow.

Release notes: [`docs/RELEASE-NOTES-0.14.1.md`](docs/RELEASE-NOTES-0.14.1.md).

## Licensing and trademark

Reference code is **MIT OR Apache-2.0** (`LICENSE-MIT`, `LICENSE-APACHE`). The
specification text is **CC BY 4.0** (`LICENSE-SPEC`); the conformance vectors are
**CC0 1.0** (`tests/vectors/LICENSE`). The accelerated encoder is a separate
repository under **GPL-3.0-only** with a commercial licence for closed-source
embedding; nothing GPL is required to build or use the core. `NOTICE` states the
arrangement.

The name LDSA and any associated marks are project identifiers. No trademark
license is granted by the copyright or specification licenses; see
`TRADEMARK.md`.
