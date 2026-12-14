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
and archival container** for `.dsf` and `.dff` masters (**DSD64–DSD1024**,
stereo and multichannel up to 8 channels).

Raw DSD files have no frame checksums, no seek index, and no canonical audio
hash. LDSA compresses the untouched 1-bit bitstream with a **static 64-tap
integer FIR predictor and binary range coder** (zero floats and zero divisions
in the decoder), wraps it in independent CRC-32C frames with O(1) seek and a
format-agnostic SHA-256 `HASH`, and ships the entire reference core and CLI in
**zero-dependency Rust** (`MIT OR Apache-2.0`).

| | Measured vs WavPack 5.8.1 `-h` (Intel i5-9500 6c/6t · Linux 7.0.14) |
|---|---|
| **Full 179-file library (56.36 GB · 0.18.0 re-measured 2026-12-14)** | **2.82× unpack** (`137.01` vs `48.51 MB/s`) · **2.61× audit** (`121.92` vs `46.69`) · **2.43× encode** (`98.72` vs `40.69`) · **2.46× verify** (`52.72`, `179/179`) · **1.58× 1t encode** (`20.98` vs `13.31`) |
| **10-file public DSD64–256 (2.21 GB)** | **2.56× unpack** (`125.88` vs `49.11 MB/s`) · **2.07× encode** (`94.45`) · **2.24× audit** (`109.23`) · **2.23× verify** (`51.40`, `10/10`) · **1.46×–1.54× on 1 core** |
| **`0.18.0` decode & audit gains** | **Mini-25 (8.09 GB): 136.15 MB/s unpack (`+11.2%`), 124.81 audit (`+12.5%`), 53.54 verify** · **6ch unpack 130.6 MB/s (`+14.4%`)** · **6ch audit 121.0** · **stereo audit 123.6** · **DSD64 ref 140.0 (3.08×)** |
| **Compression density** | **All 179 files: −3.54%** (`1.8887×` vs `1.8219×`, ~1.10 GB saved) · **DSD64 −8.47%** · **Six-channel −6.24%** · **DSD128 −0.91%** · **Public −1.03%** (**Studio DSD256 −1.63%**, Synthetic PCM→DSD `+0.90%`) |
| **Determinism & integrity** | **Bit-identical** across scalar, 1t, and Nt (`0.16` / `0.17` / `0.18` archive bytes unchanged, `0/25` mismatches) · **179/179** library & **10/10** public verified (incl. non-zero DSF tails where `wavpack -v` aborts) |
| **Core & assurance** | **0 external crates** · **135** core/CLI tests (+**19** in `ldsa-fast`) · **33 pinned conformance/hostile fixtures** · 6 `cargo-fuzz` targets |

> **Status: 0.18.0, wire revision 2.** Pre-1.0 and not yet frozen; every wire
> change bumps the revision, and revision-1 archives remain readable. `0.18.0`
> keeps wire revision 2 and encoder output byte-identical to `0.16.0` / `0.17.0`.

### What's new in 0.18.0

- **Four-chain multichannel decode (`4ch` whole, `6ch` 4+2, `8ch` 4+4):** Four
  adjacent tag-2 channels now decode in a single `fir::unpack_quad_into` loop.
  On a 560 MB 5.1 DSD64 track: unpack **114.2 → 130.6 MB/s** at 6t (**+14.4%**)
  and **21.6 → 24.2 MB/s** at 1t (**+12.2%**).
- **Canonical MSB-first `audit`:** Removes the redundant double bit-reversal on
  DSF archives via `FrameReader::set_canonical` and `AudioHasher::new_canonical`.
  Stereo audit **109.4 → 123.6 MB/s** at 6t (**+13.1%**) and **23.3 → 26.3 MB/s**
  at 1t (**+12.7%**); 6-channel audit **105.4 → 121.0 MB/s** (**+14.8%**).
  On Mini-25 (8.09 GB): audit **124.81 MB/s** (**+12.5%**) and unpack
  **136.15 MB/s** (**+11.2%**).
- **DSF writer fix:** Unpacking a DSDIFF-sourced `.ldsa` archive to `.dsf` now
  converts MSB-first audio into standard LSB-first DSF order with
  `bitsPerSample = 1` (fixing a silent bit-reversal / `bitsPerSample = 8` bug).
- **DSDIFF input & recursive batch mode in `ldsa-fast`:** Native `.dff` magic
  sniffing (`DSD ` / `FRM8`) and `ldsa-fast DIR OUTDIR` library mirroring.
- **Full 179-file (56.36 GB) & 10-file public sweeps completed:** Both matrices
  are live below and in [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md).
- Hardware SHA-NI / ARMv8 SHA2 remains a commercial-tier accelerator; the open
  crates ship pure-Rust software SHA-256 with canonical audit.

See [`docs/RELEASE-NOTES-0.18.0.md`](docs/RELEASE-NOTES-0.18.0.md)
(previous: [`0.17.0`](docs/RELEASE-NOTES-0.17.0.md),
[`0.16.0`](docs/RELEASE-NOTES-0.16.0.md),
[`0.15.0`](docs/RELEASE-NOTES-0.15.0.md)).

---

## Quick start

```sh
cargo install ldsa-cli           # MIT/Apache-2.0 reference CLI (scalar, 0 dependencies)
cargo install ldsa-fast          # optional GPL-3.0 AVX2/NEON SIMD encoder + threaded reader

# Reference CLI (DSF and DSDIFF, DSD64–DSD1024)
ldsa pack    input.dsf output.ldsa          # 64-tap FIR compressed archive + canonical HASH
ldsa convert input.dff output.ldsa          # uncompressed LDSA-RAW re-wrap + canonical HASH
ldsa audit   output.ldsa                    # verify layout, every frame CRC-32C, and master HASH
ldsa unpack  output.ldsa back.dsf [--dff]   # lossless restore to DSF or DSDIFF
ldsa info    --json output.ldsa             # inspect geometry, flags, tags, and HASH

# Accelerated CLI (bit-identical output, multi-threaded, DSF + DSDIFF + batch directories)
ldsa-fast input.dsf output.ldsa --threads 6 --verify
ldsa-fast input.dff output.ldsa --threads 6 --verify
ldsa-fast ~/Music/DSD ~/Music/DSD-ldsa --threads 6 --verify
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
| Decoder complexity | raw | DST | 6-stage 20-bit adaptive IIR + 256-entry adaptive table | **static 64-tap `i8` FIR + 16 static bins (0 float, 0 div)** |
| Thread-count determinism | — | — | size varies (`<0.08%`) | **bit-identical (1t / Nt / scalar)** |
| Verified ingest on padded DSF tails | — | — | `-v` aborts on non-zero pad | **100% pass (hashes true bit count)** |
| Uncompressed archival profile | native | native | none | **LDSA-RAW (uncompressed framed profile)** |
| Extension metadata | trailing ID3v2 | chunks | APEv2 + wrapper | **strict `EXTB` (`HASH`, `ID3 `, `PRIO`)** |
| Reference core dependencies | — | — | C library | **0 external crates (MIT/Apache-2.0)** |

---

## Benchmarks

Host: Intel Core i5-9500 (6c/6t, no SHA-NI), 10 GiB RAM, Linux 7.0.14, 64 KiB
LDSA frames, page-cache warmed, exact same thread count for both tools.
WavPack 5.8.1 `-h` is WavPack's maximum DSD compression mode (`-hh` produces
identical output on DSD).

<p align="center">
  <img src="docs/assets/throughput.png" alt="Throughput — LDSA 0.18.0 vs WavPack 5.8.1 -h (green = LDSA faster, gray = WavPack baseline)" width="100%">
</p>

### Full 179-file library sweep (56.36 GB · DSD64 & DSD128 · 179/179 exit 0)

Every valid WavPack-compatible file in the reference library (stereo and
six-channel). Re-measured on `0.18.0` on 2026-12-14; archive bytes are
bit-identical to `0.17.0`, so density is unchanged while decode and audit are
faster:

| Operation (56.36 GB · 179 files) | Threads | LDSA | WavPack `-h` | **Speedup** |
|---|---:|---:|---:|---:|
| **Encode** | 1 | **20.98 MB/s** | 13.31 MB/s | **1.58×** |
| **Encode** | 6 | **98.72 MB/s** | 40.69 MB/s | **2.43×** |
| **Verify** (encode + read-back)\* | 6 | **52.72 MB/s** (`179/179`) | 21.45 MB/s (`175/179`) | **2.46×** |
| **Audit** (decode + canonical SHA-256) | 6 | **121.92 MB/s** | 46.69 MB/s | **2.61×** |
| **Unpack** | 6 | **137.01 MB/s** | 48.51 MB/s | **2.82×** |

**Whole-library & category density vs WavPack `-h`:**
- **All 179 files:** **−3.54%** smaller (`1.8887×` vs `1.8219×`, ~1.10 GB saved)
- **DSD64:** **−8.47%** · **Six-channel:** **−6.24%** · **DSD128:** **−0.91%**
\*WavPack `-v` aborts on 4 non-zero-padded DSF files (`175/179`); LDSA verifies
all `179/179`.

### Reproducible 10-file public corpus (2.21 GB · DSD64–DSD256)

Fresh `0.17.0` run on both tools (`0.18.0` encode is byte-identical; `0.18.0`
audit is +13.1% faster). Density: **−1.03%** overall (`2.1176×` vs `2.0959×`),
**Studio DSD256 −1.63%** (`7/7` win), **Synthetic PCM → DSD `+0.90%`** (sole
trailing group):

| Operation (10-file public) | 6t LDSA | 6t WavPack | **6t speedup** | 1t LDSA | 1t WavPack | **1t speedup** |
|---|---:|---:|---:|---:|---:|---:|
| **Encode** | **94.45 MB/s** | 45.70 MB/s | **2.07×** | **20.22 MB/s** | 13.82 MB/s | **1.46×** |
| **Verify (matched 4)\*** | **51.40 MB/s** | 23.10 MB/s | **2.23×** | **10.81 MB/s** | 7.24 MB/s | **1.49×** |
| **Audit** (decode + hash) | **109.23 MB/s** | 48.83 MB/s | **2.24×** | **23.35 MB/s** | 15.13 MB/s | **1.54×** |
| **Unpack** | **125.88 MB/s** | 49.11 MB/s | **2.56×** | **23.47 MB/s** | 15.26 MB/s | **1.54×** |

\*WavPack `-v` aborts on 6 of 10 non-zero-padded DSF files (`4/10` pass); LDSA
verifies all `10/10` at **51.40 MB/s** (6t).

### `0.18.0` Decode, Audit & Mini-25 Measurements (same host)

| Operation | `0.17.0` | `0.18.0` | **Delta** |
|---|---:|---:|---:|
| **Mini-25 Unpack (6t · 25 files · 8.09 GB)** | 122.42 MB/s | **136.15 MB/s** | **+11.2%** |
| **Mini-25 Audit (6t · 25 files · 8.09 GB)** | 110.95 MB/s | **124.81 MB/s** | **+12.5%** |
| **Mini-25 Verify (6t · 25 files · 8.09 GB)** | 51.46 MB/s | **53.54 MB/s** | **+4.0%** |
| **Unpack 6ch (6t / 1t)** | 114.2 / 21.6 MB/s | **130.6 / 24.2 MB/s** | **+14.4% / +12.2%** |
| **Audit 6ch (6t)** | 105.4 MB/s | **121.0 MB/s** | **+14.8%** |
| **Audit stereo (6t / 1t)** | 109.4 / 23.3 MB/s | **123.6 / 26.3 MB/s** | **+13.1% / +12.7%** |
| *Reference DSD64 stereo unpack (`0.17` / `0.18`)* | — | **140.0 MB/s** (6t) · **27.7 MB/s** (1t) | **3.08× / 1.71× WavPack** |

### Compression density across rates & corpora

<p align="center">
  <img src="docs/assets/density.png" alt="Compression Density — LDSA 0.18.0 vs WavPack 5.8.1 -h (green = LDSA smaller, red = LDSA larger)" width="100%">
</p>

**Why LDSA wins despite a much lighter model:** LDSA fits a static 64-tap `i8`
Wiener FIR + 16 static probability bins directly to each channel-frame — cutting
the full 56.36 GB library by **−3.54%** (**−8.47%** DSD64, **−6.24%**
six-channel, **−0.91%** DSD128), Studio DSD256 by **−1.63%**, and the public
DSD64–DSD256 corpus by **−1.03%**. Only Synthetic PCM→DSD (`+0.90%`, 3
`sox-dsd` files) trails WavPack's heavier 6-stage 20-bit adaptive IIR cascade.

Full tables, methodology, caveats, and the 10-file public SHA-256 manifest live
in [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md). Run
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
| **Execution** | Scalar, single-threaded | AVX2 (x86-64) / NEON (ARM64) + N-thread pipeline + batch `DIR` |
| **Output bytes** | Defines the wire | **Bit-identical** to `ldsa pack` (differential-fuzzed) |
| **Required to read/write?** | Complete standalone codec & CLI | Optional speed upgrade only |

---

## Repository layout & development

- [`crates/ldsa-core`](crates/ldsa-core) — container, frame reader (`ScaledLut`,
  2-chain & 4-chain quad decode, canonical audit), 64-tap FIR and scalar range
  codec, streaming DSF/DSDIFF adapters, LDSAM v3 sidecar, canonical SHA-256,
  CRC-32C. Pure `std` Rust (`EncodeConfig` in `ldsa_core::format` exposes
  `probs_stride`, `empirical_sigma`, and `batch_cap`).
- [`crates/ldsa-cli`](crates/ldsa-cli) — reference `ldsa` binary (`info`,
  `audit`, `convert`, `pack`, `unpack`) and `genvec` conformance vector
  generator.
- [`spec/SPEC.md`](spec/SPEC.md) — normative container and codec specification.
- [`tests/vectors`](tests/vectors) — 27 pinned conformance files + 6 hostile
  invalid fixtures (`SHA256SUMS`), plus the out-of-tree revision-1 64 KiB
  fixture.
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
- [x] [Reproducible 10-file DSD64–DSD256 public corpus benchmark](docs/BENCHMARKS.md#3-10-file-public-corpus)
  and full 179-file library sweep.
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