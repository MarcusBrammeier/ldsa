<p align="center">
  <img src="docs/assets/hero.png" alt="LDSA — Leviathan Delta-Sigma Audio: 1-bit DSD container & reference codec" width="100%">
</p>

<p align="center">
  <a href="https://github.com/MarcusBrammeier/ldsa/actions/workflows/ci.yml"><img src="https://github.com/MarcusBrammeier/ldsa/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/MarcusBrammeier/ldsa/actions/workflows/fuzz.yml"><img src="https://github.com/MarcusBrammeier/ldsa/actions/workflows/fuzz.yml/badge.svg" alt="Fuzz"></a>
  <a href="https://crates.io/crates/ldsa-core"><img src="https://img.shields.io/crates/v/ldsa-core.svg" alt="crates.io"></a>
  <a href="https://docs.rs/ldsa-core"><img src="https://docs.rs/ldsa-core/badge.svg" alt="docs.rs"></a>
  <a href="LICENSE-APACHE"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg" alt="License"></a>
  <img src="https://img.shields.io/badge/MSRV-1.87-orange.svg" alt="MSRV 1.87">
  <img src="https://img.shields.io/badge/dependencies-0-brightgreen.svg" alt="Zero Dependencies">
</p>

<p align="center">
  <a href="#quick-start">Quick Start</a> ·
  <a href="#why-ldsa">Why LDSA</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="#container-layout">Wire Layout</a> ·
  <a href="#ldsa-vs-ldsa-fast">ldsa-fast</a> ·
  <a href="spec/SPEC.md">Specification</a> ·
  <a href="docs/BENCHMARKS.md">Full Benchmarks</a>
</p>

---

**LDSA** (*Leviathan Delta-Sigma Audio*) is a **lossless 1-bit PDM (DSD) codec
and archival container** for `.dsf` and `.dff` masters (DSD64–DSD512, stereo and
multichannel).

Raw DSD files have no frame checksums, no seek index, and no canonical audio
hash. LDSA compresses the untouched 1-bit bitstream with a **64-tap integer FIR
predictor and range coder**, wraps it in independent CRC-32C frames with O(1)
seek and a format-agnostic SHA-256 `HASH`, and ships the entire reference core
and CLI in **zero-dependency Rust** (`MIT OR Apache-2.0`).

| | Measured (`0.14.1` vs WavPack 5.8.1 `-h` · 58.0 GB / 183 files · 6c i5-9500) |
|---|---|
| **Throughput (6t)** | **1.56× encode** (`63.6` vs `40.7 MB/s`) · **1.52× verify** · **1.39× audit** · **1.44× unpack** (`69.7 MB/s`) |
| **Density** | **−5.69% smaller on DSD64/SACD** (88 tracks, 627 MB saved) · **−1.34% overall** · DSD128 `+0.98%`; on the public 10-file set WavPack is **2.60% smaller** |
| **Determinism** | **Bit-for-bit identical** output across scalar, 1-thread, and N-thread SIMD (same SHA-256) |
| **Memory & Integrity** | **15–20 MB peak RSS** (`40.9 MB` verify) · **183/183** verified (incl. non-zero-padded DSF tails where `wavpack -v` aborts) |
| **Core & Assurance** | **0 external crates** · 115 core/CLI tests (+18 in `ldsa-fast`) · **33 pinned vector/hostile fixtures** · 6 `cargo-fuzz` targets |

> **Status: 0.14.1, wire revision 2.** Pre-1.0 and not yet frozen; every wire
> change bumps the revision, and revision-1 archives remain readable.

---

## Quick start

```sh
cargo install ldsa-cli           # MIT/Apache-2.0 reference CLI (scalar, 0 dependencies)
cargo install ldsa-fast          # optional GPL-3.0 AVX2/NEON SIMD encoder + threaded reader

# Reference CLI (DSF and DSDIFF)
ldsa pack    input.dsf output.ldsa          # 64-tap FIR compressed archive + canonical HASH
ldsa convert input.dff output.ldsa          # uncompressed LDSA-RAW re-wrap + canonical HASH
ldsa audit   output.ldsa                    # verify layout, every frame CRC-32C, and master HASH
ldsa unpack  output.ldsa back.dsf [--dff]   # lossless restore to DSF or DSDIFF
ldsa info    --json output.ldsa             # inspect geometry, flags, tags, and HASH

# Accelerated CLI (bit-identical output, multi-threaded)
ldsa-fast input.dsf output.ldsa --threads 6 --verify
ldsa-fast audit  output.ldsa --threads 6
ldsa-fast unpack output.ldsa back.dsf --threads 6 [--dff]
```

Prebuilt binaries for Linux (`x86_64` gnu/musl, `aarch64`), macOS (`arm64`,
`x86_64`), and Windows (`x86_64`) with `SHA256SUMS` are attached to every
[GitHub Release](https://github.com/MarcusBrammeier/ldsa/releases).

---

## Why LDSA?

| Capability | DSF | DSDIFF / DST | WavPack DSD | **LDSA** |
|---|---|---|---|---|
| Per-frame integrity | none | none | per-block CRC | **header + payload CRC-32C** |
| Damage isolation | whole file | whole file | per-block | **independent 64 KiB frames** |
| Random seek index | none | none | yes | **O(1) offset table** |
| Canonical master `HASH` | none | none | raw MD5 (format-bound) | **MSB-first SHA-256 (DSF = DSDIFF)** |
| Thread-count determinism | — | — | size varies (`<0.08%`) | **bit-identical (1t / Nt / scalar)** |
| Verified ingest on padded DSF tails | — | — | `-v` aborts on non-zero pad | **100% pass (hashes true bit count)** |
| Uncompressed archival profile | native | native | none | **LDSA-RAW (uncompressed framed profile)** |
| Extension metadata | trailing ID3v2 | chunks | APEv2 + wrapper | **strict `EXTB` (`HASH`, `ID3 `, `PRIO`)** |
| Reference core dependencies | — | — | C library | **0 external crates (MIT/Apache-2.0)** |

---

## Benchmarks

Measured on **58.0 GB / 183 real DSD tracks** (88 DSD64, 95 DSD128; 174 stereo,
9 six-channel) plus a **reproducible 10-file public DSD64–DSD256 corpus**, on
an Intel i5-9500 (6c/6t, Linux 7.0.14), `ldsa`/`ldsa-fast` `0.14.1` vs WavPack
`5.8.1 -h` (`-h` is WavPack's maximum DSD mode).

<p align="center">
  <img src="docs/assets/throughput.png" alt="Throughput — LDSA 0.14.1 vs WavPack 5.8.1 -h on 58.0 GB Real DSD Library" width="100%">
</p>

<p align="center">
  <img src="docs/assets/density.png" alt="Compression Density — LDSA vs WavPack -h across DSD64, DSD128, 6ch, and the public set" width="100%">
</p>

**Why the density crossover happens:** LDSA's 64-tap linear FIR predictor
models longer bit history than WavPack `-h`'s short-history DSD context — cutting
DSD64/SACD files by **5.69%** overall (and up to **20–38%** on loud, spectrally
dense material). On quiet passages and DSD256-heavy material, where short
repeating patterns dominate, WavPack's lower-order context edges ahead by
**1.0–2.7%**.

Full tables, 1-thread decode numbers, methodology, caveats, and the 10-file
public corpus (with source URLs and SHA-256 hashes) are in
[`docs/BENCHMARKS.md`](docs/BENCHMARKS.md). Run `benchmarks/sweep.sh` on your
own hardware ([`benchmarks/README.md`](benchmarks/README.md)); open an issue for
methodology corrections.

---

## Container layout

<p align="center">
  <img src="docs/assets/container-wire.png" alt="LDSA Container Wire Layout: Superblock (64 B) | Frames (LFRM + body) | Index (u64 offsets) | EXTB | LEND (32 B)" width="100%">
</p>

- **Zero inter-frame state:** every `LFRM` frame carries its own 32-byte header
  (64 bytes for 4–8 channels), running DC disparity, header CRC-32C, and payload
  CRC-32C. Seek is O(1), decode parallelizes linearly, and a corrupt frame never
  poisons its neighbors.
- **Zero-gap tiled validation:** `Superblock`, `Frames`, `Index`, `EXTB`, and
  `LEND` must tile the file with zero unauthenticated gaps; reserved bytes must
  be zero.
- **Canonical master `HASH`:** hashes the decoded 1-bit master one byte per
  channel, chronological MSB-first, truncated to `total_bits_per_channel` — so
  the same recording yields the exact same SHA-256 whether ingested from `.dsf`,
  `.dff`, or a studio file with non-zero DSF tail padding.
- **LDSA-RAW:** clearing `PAYLOAD_CODEC` (`ldsa convert` / `ldsa pack --raw`)
  stores the raw bitstream in the exact same framed, CRC-verified, indexed
  container with zero codec overhead.

Normative wire specification: [`spec/SPEC.md`](spec/SPEC.md).

---

## `ldsa` vs `ldsa-fast`

The wire format has **one** implementation and it lives here in the permissive
core. [`ldsa-fast`](https://github.com/MarcusBrammeier/ldsa-fast) is a separate
crate that accelerates encoding and reading without ever changing a single
output byte:

| | `ldsa` (this repo) | [`ldsa-fast`](https://github.com/MarcusBrammeier/ldsa-fast) |
|---|---|---|
| **Licence** | **MIT OR Apache-2.0** | **GPL-3.0-only** ([commercial option](https://github.com/MarcusBrammeier/ldsa-fast/blob/main/COMMERCIAL.md)) |
| **Dependencies** | **0 external crates** | `ldsa-core` only |
| **Execution** | Scalar, single-threaded | AVX2 (x86-64) / NEON (ARM64) + N-thread pipeline |
| **Output bytes** | Defines the wire | **Bit-identical** to `ldsa pack` (differential-fuzzed) |
| **Required to read/write?** | Complete standalone codec & CLI | Optional speed upgrade only |

---

## Repository layout & development

- [`crates/ldsa-core`](crates/ldsa-core) — container, frame reader, 64-tap FIR
  and scalar range codec, streaming DSF/DSDIFF adapters, LDSAM v3 sidecar,
  canonical SHA-256, CRC-32C. Pure `std` Rust (`EncodeConfig` in
  `ldsa_core::format` exposes `probs_stride`, `empirical_sigma`, and
  `batch_cap`).
- [`crates/ldsa-cli`](crates/ldsa-cli) — reference `ldsa` binary (`info`,
  `audit`, `convert`, `pack`, `unpack`) and `genvec` conformance vector
  generator.
- [`spec/SPEC.md`](spec/SPEC.md) — normative container and codec specification.
- [`tests/vectors`](tests/vectors) — 27 pinned conformance files + 6 hostile
  invalid fixtures (`SHA256SUMS`), plus the out-of-tree revision-1 64 KiB
  fixture. Includes revision-1, 64 KiB, DSDIFF, and LDSAM golden vectors.
- [`fuzz/`](fuzz) — 4 `cargo-fuzz` targets (`container`, `dsf`, `dff`, `ldsam`)
  seeded with the conformance corpus.
- [`docs/`](docs) — [`ARCHITECTURE.md`](docs/ARCHITECTURE.md),
  [`TESTING.md`](docs/TESTING.md), [`BENCHMARKS.md`](docs/BENCHMARKS.md), and
  release notes.

```sh
cargo test --release
cargo build --release
./target/release/ldsa info  tests/vectors/archive-k16.ldsa
./target/release/ldsa audit tests/vectors/archive-k16.ldsa
```

---

## 1.0 checklist

- [ ] Freeze the current wire revision and stop adding framing changes.
- [ ] Ship an independent clean-room decoder that passes the vector matrix.
- [ ] Run the benchmark sweep on ARM64 hardware and on DSD512 material.
- [x] Vector matrix for 64 KiB, footer, fast-start, multi-channel, non-byte
  tails, and hostile fixtures.
- [x] Revision-1 compatibility corpus.
- [x] Standalone `k=8`, `HASH`, `PRIO` v2, non-zero layout, and FIR tag 1
  vectors.
- [x] [Reproducible 10-file DSD64–DSD256 public corpus benchmark](docs/BENCHMARKS.md#10-file-public-corpus).
- [x] Prebuilt binaries for Linux (`x86_64` gnu/musl, `aarch64`), macOS
  (`arm64`/`x86_64`), and Windows `x86_64` from the tag-triggered release
  workflow.

---

## Licensing

Reference code is dual-licensed under **MIT OR Apache-2.0**
([`LICENSE-MIT`](LICENSE-MIT), [`LICENSE-APACHE`](LICENSE-APACHE)). The
specification text is **CC BY 4.0** ([`LICENSE-SPEC`](LICENSE-SPEC)); the
conformance vectors are **CC0 1.0**
([`tests/vectors/LICENSE`](tests/vectors/LICENSE)). Nothing GPL is required to
build, embed, read, or write LDSA files ([`NOTICE`](NOTICE)).

The name LDSA and any associated marks are project identifiers; trademark terms
are in [`TRADEMARK.md`](TRADEMARK.md).
