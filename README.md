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
and archival container** for `.dsf` and `.dff` masters (DSD64–DSD1024, stereo and
multichannel).

Raw DSD files have no frame checksums, no seek index, and no canonical audio
hash. LDSA compresses the untouched 1-bit bitstream with a **64-tap integer FIR
predictor and range coder**, wraps it in independent CRC-32C frames with O(1)
seek and a format-agnostic SHA-256 `HASH`, and ships the entire reference core
and CLI in **zero-dependency Rust** (`MIT OR Apache-2.0`).

| | Measured (0.17.0 · 10-file public corpus · 2.21 GB · 6c i5-9500 · Linux 7.0.14) |
|---|---|
| **Throughput (6t)** | **2.07× encode** (`94.5` vs `45.7 MB/s`) · **2.23× verify** (`51.4 MB/s`) · **2.24× audit** (`109.2 MB/s`) · **2.56× unpack** (`125.9 MB/s`) |
| **Throughput (1t)** | **1.46× encode** (`20.2` vs `13.8 MB/s`) · **1.49× verify** (`10.8 MB/s`) · **1.54× audit / unpack** (`23.4 / 23.5 MB/s`) |
| **Decode (0.17.0, reference track)** | **27.7 MB/s unpack at 1t · 140 MB/s at 6t** on a 136 MB DSD64 track (**−22.6% / −20.5%** vs 0.16.1), **1.71× / 3.08×** WavPack 5.8.1 |
| **Density (0.17.0 encoder, byte-identical to 0.18.0)** | **−8.9% smaller on DSD64/SACD** (16-file sample; was −5.7%) · DSD128 **−1.0%** (was +1.0%) · public DSD64–DSD256 set **−1.03%** (was +2.7%) · full 179-file library **1.889× vs WavPack 1.822×** (3.7% smaller) |
| **Determinism & Integrity** | **Deterministic** within a release · **10/10** public and **183/183** library verified (incl. non-zero DSF tail padding where `wavpack -v` aborts) · 0.16.0 archives still decode byte-identically |
| **Core & Assurance** | **0 external crates** · 126 core/CLI tests (+18 in `ldsa-fast`) · **33 pinned vector/hostile fixtures** · 6 `cargo-fuzz` targets |

> **Status: 0.18.0, wire revision 2.** Pre-1.0 and not yet frozen; every wire
> change bumps the revision, and revision-1 archives remain readable. 0.18.0 is
> a decode and audit release: archives stay byte-identical to 0.17.0, and
> 0.17.0 archives decode byte-identically.

### What's new in 0.18.0

- **Multichannel decode gets the four-chain path.** Four adjacent tag-2
  channels decode in one `unpack_quad_into` call, so 4-channel frames run
  whole, 8-channel as two quads, and 6-channel as 4+2. On a 560 MB 5.1 DSD64
  track: unpack **114 → 131 MB/s** at 6 threads (+14.4%), **21.6 → 24.2 MB/s**
  at 1 thread. Wire and encoder unchanged.
- **`audit` stops reversing every byte twice.** It now asks the decoder for
  canonical MSB-first payloads and hashes them directly (`AudioHasher::
  new_canonical`). Stereo audit **109 → 124 MB/s** at 6t (+13.1%) and **23.3 →
  26.3 MB/s** at 1t; 6-channel audit **105 → 121 MB/s** at 6t.
- **DSF writer fix:** a DFF-sourced archive was unpacked to `.dsf` bit-reversed
  with `bitsPerSample = 8`. It now converts to LSB-first DSF order and writes
  `bitsPerSample = 1`, so a `.dff` archive and its `.dsf` twin round-trip to
  identical audio.
- Hardware SHA-NI / ARMv8 SHA2 is **not** part of the open release; it remains a
  commercial-tier accelerator. The software path is the shipped path.

### What's new in 0.17.0

- **Decode is 20–23% faster, wire and encoder unchanged.** `ScaledLut` folds
  `bin_scale` into the decode table, the range decoder refills 8 bytes at a
  time, and two stereo frames decode as four lockstep chains. Unpack **21.4 →
  27.7 MB/s** at 1 thread and **111 → 140 MB/s** at 6 threads; audit −22% at 1t.
  That is **1.71× / 3.08×** WavPack 5.8.1 for unpack on the same track.
- New public `fir::unpack_quad_into` and
  `frame::decode_frame_image_pair_into`; a hand-built `FirModel` with
  `bin_scale = 0` now keeps the prediction sign.
- **Density is 0.16.0's:** encoder output is byte-identical (public 10-file set
  **−3.60%**, **1.03% smaller than WavPack `-h`**). The full 0.17.0 sweeps are
  in progress.

### What's new in 0.16.0

- **Diagonal loading removed from the LPC solve** (`r[0] *= 1.001` →
  `1.000001`). Encoder-only: **−8.34%** on the worst quiet DSD64 track,
  **−3.60%** on the 10-file public set (now **1.03% smaller than WavPack `-h`**
  instead of 2.67% larger), **−1.99%** on a 16-file DSD128 sample, which flips
  that category. Wire, decoder and speed are unchanged.
- **`probs` rounded to the nearest step** instead of truncated (up to 7/2048 of
  downward bias removed).
- **Pathological-stream tests** (silence, `FF`, `55`, `AA`, `33`, `0F`, `03`,
  PRBS) pin `fit`/`pack`/`unpack` against degenerate inputs; core is 125 tests.

### What's new in 0.15.0

- **Two-channel lockstep decode in `ldsa-core`** (`unpack_pair_into`): pairs
  adjacent FIR channels in one loop with fused DSF bit-order assembly, lifting
  single-thread decode by **+51–56%** (19.3–19.4 MB/s, clearing WavPack `-h` on
  one core) across the reference CLI, players and `ldsa-fast`.
- **Persistent streaming encode pipeline in `ldsa-fast`**: per-batch thread
  spawning replaced by one worker pool, a bounded job window, an ordered
  `BTreeMap` writer and `Arc`-shared payload hashing — saturating all six cores
  (96.8 MB/s encode, 105.8 MB/s unpack).
- **Word-wise `pack_bits` and DFF zero-copy**: branchy bit-by-bit unpacking
  replaced by `u64::from_be_bytes(..).reverse_bits()` in both crates.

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

Host: Intel Core i5-9500 (6c/6t), 10 GiB RAM, Linux 7.0.14, 64 KiB LDSA frames,
page-cache warmed, exact same thread count for both tools. WavPack 5.8.1 `-h` is
WavPack's maximum DSD compression mode (`-hh` produces identical output on DSD).

**0.17.0 — reproducible 10-file public corpus (2.21 GB · DSD64–DSD256).**
Fresh 0.17.0 run on both tools. The encoder is unchanged from 0.16.0, so density
is **2.1176× vs WavPack 2.0959×** — **1.03% smaller** on this DSD256-heavy set —
while the decode chain shows up across verify, audit and unpack:

| Operation | 6t LDSA | 6t WavPack | 6t speedup | 1t LDSA | 1t WavPack | 1t speedup |
|---|---:|---:|---:|---:|---:|---:|
| Encode | 94.45 MB/s | 45.70 MB/s | 2.07× | 20.22 MB/s | 13.82 MB/s | 1.46× |
| Verify (matched 4)* | 51.40 MB/s | 23.10 MB/s | 2.23× | 10.81 MB/s | 7.24 MB/s | 1.49× |
| Audit (decode + hash) | 109.23 MB/s | 48.83 MB/s | 2.24× | 23.35 MB/s | 15.13 MB/s | 1.54× |
| Unpack | 125.88 MB/s | 49.11 MB/s | 2.56× | 23.47 MB/s | 15.26 MB/s | 1.54× |

\*WavPack `-v` aborts on 6 of the 10 files due to non-zero DSF tail padding (4/10
pass); LDSA 0.17.0 verifies all 10/10 at 51.40 MB/s (6t).

<p align="center">
  <img src="docs/assets/throughput.png" alt="Throughput — LDSA 0.17.0 vs WavPack 5.8.1 -h on the 10-file public DSD64–DSD256 corpus (2.21 GB)" width="100%">
</p>

**0.14.1 — 58.0 GB / 183-file library sweep (speed baseline; density superseded
by 0.17.0).** 88 DSD64 + 95 DSD128 tracks (174 stereo, 9 six-channel). The
ratios below are the 0.14.1/0.15.0 figures. The 0.16.0 encoder improves on them:
a 16-file size-stratified re-sample of the same library measures **DSD64
−3.45%** and **DSD128 −1.99%** versus 0.15.0 (ratio 2.140 vs WavPack 1.949, and
1.781 vs 1.763). The full 183-file 0.16.0 re-run will be posted here.

| Group (58.0 GB sweep) | Files | Source MB | LDSA ratio | WavPack ratio | LDSA vs WavPack |
|---|---:|---:|---:|---:|---:|
| All | 183 | 57,945.1 | 1.8521× | 1.8274× | −1.34% |
| DSD64 (SACD) | 88 | 21,476.9 | 2.0662× | 1.9487× | −5.69% |
| DSD128 | 95 | 36,468.3 | 1.7456× | 1.7628× | +0.98% |
| Six-channel | 9 | 5,946.3 | 2.0439× | 2.0037× | −1.97% |

**0.14.1 183-file throughput baseline** (pre-pipeline/lockstep): Encode 6t 63.64
vs 40.68 MB/s (1.56×), Verify 6t 32.08 (183/183) vs 21.12 MB/s (179/183, 1.52×),
Audit 6t 64.80 vs 46.75 MB/s (1.39×), Unpack 6t 69.70 vs 48.47 MB/s (1.44×),
Encode 1t 15.39 vs 13.32 MB/s (1.16×). Peak RSS 15–20 MB (40.9 MB verify).

<p align="center">
  <img src="docs/assets/density.png" alt="Compression Density — LDSA vs WavPack -h across DSD64, DSD128, 6ch, and the public set" width="100%">
</p>

*Chart is 0.17.0 artwork; the numbers are in the tables above.*

**Why the density crossover happens:** LDSA fits a per-frame 64-tap integer
Wiener FIR directly to each channel's short-lag spectrum, cutting DSD64/SACD
masters by **8.9%** in the 0.16.0 sample (and up to **20–38%** on loud,
spectrally dense tracks), and the public DSD64–DSD256 set is now **1.03%
smaller** than WavPack `-h`. WavPack's **6-stage 20-bit adaptive IIR cascade
with a 256-entry probability table** still edges ahead on the quietest DSD128
passages (+5–9% on those tracks), which is where the remaining work is.

Full tables, methodology, caveats, and the 10-file public manifest (source URLs
and SHA-256 hashes) live in
[`docs/BENCHMARKS.md`](docs/BENCHMARKS.md). Run
[`benchmarks/sweep.sh`](benchmarks/sweep.sh) on your own hardware
([`benchmarks/README.md`](benchmarks/README.md)); open an issue for methodology
corrections.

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
- [ ] Run the benchmark sweep on ARM64 hardware and on DSD512/DSD1024 material.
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
